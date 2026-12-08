//! The files of an import, written to storage before the one transaction that records
//! them with the boards, and what the import does once that transaction is committed.
//!
//! Each file is unpacked from the archive into a temporary file of a staging directory
//! of the import's own, then written to a place marked as being written: what nothing
//! records is taken back, whether the import gives up or its client goes away.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use fvoci_model::{CleanFilename, Container, ContainerKind, ContainerMember};
use serde_json::Value;
use tokio::fs;
use unicode_normalization::UnicodeNormalization as _;

use super::MAX_UNPACKED_BYTES;
use super::archive::{Archive, check_entry, entry_limit, entry_name};
use crate::app::App;
use crate::app::container_copies::counted_as;
use crate::app::doomed::Doomed;
use crate::app::files::{StoredTextExtraction, stored_extension};
use crate::app::loose_objects::WrittenPlace;
use crate::app::plans::StorageReservationGuard;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::extract_file_text_from_path_async;
use crate::metrics::{ContainerWork, CourseSource};

/// Stored size and extracted plain text outcome produced by [`StagedFiles::store`].
pub(super) struct StoredStagedFile {
    pub(super) size: u64,
    pub(super) extraction: StoredTextExtraction,
}

/// The files an import has written so far, none of them recorded yet: each is given up
/// ([`StagedFiles::give_up`]) unless the transaction that records them commits
/// ([`StagedFiles::settle`]). Dropped, its staging directory goes, and the places it
/// wrote are left to the housekeeping of what is marked as being written.
#[must_use = "the files written must be settled or given up"]
pub(super) struct StagedFiles {
    app: App,
    /// Made with the first file to unpack.
    dir: Option<Doomed>,
    written: Vec<WrittenPlace>,
    /// Atomic organization storage reservation held until the import commits or rolls back.
    reservation: Option<StorageReservationGuard>,
}

impl StagedFiles {
    /// Nothing written yet, by `app`.
    pub(super) fn begin(app: &App) -> Self {
        Self {
            app: app.clone(),
            dir: None,
            written: Vec::new(),
            reservation: None,
        }
    }

    /// Where the next file is unpacked before it is stored: one temporary file of the
    /// staging directory, which is made the first time.
    ///
    /// # Errors
    ///
    /// Returns an internal error if the staging directory cannot be made.
    pub(super) async fn unpacked(&mut self) -> Result<PathBuf, AppError> {
        if let Some(dir) = &self.dir {
            return Ok(dir.path().join("entry"));
        }
        let path = self
            .app
            .config()
            .tmp_dir()
            .join(format!("import-stage-{}", new_secret()));
        fs::create_dir_all(&path).await.map_err(|error| {
            AppError::internal(format_args!("cannot create staging directory: {error}"))
        })?;
        let dir = self.dir.insert(Doomed::directory(path));
        Ok(dir.path().join("entry"))
    }

    /// Writes the file unpacked where [`StagedFiles::unpacked`] says to the place
    /// `path`, marked as being written, extracts bounded searchable text for supported
    /// document formats outside any database transaction, and takes the unpacked file
    /// away. What is written so far is held against the organization's room.
    ///
    /// # Errors
    ///
    /// Returns what marking the place and writing to it return, an internal error if
    /// the unpacked file cannot be read, and what [`App::check_org_storage_room`]
    /// returns for what is written so far, the file among it. A file written stays
    /// to be given up with the others.
    pub(super) async fn store(&mut self, path: &str) -> Result<StoredStagedFile, AppError> {
        let unpacked = self.unpacked().await?;
        let marked = match self.app.mark_place(path).await {
            Ok(marked) => marked,
            Err(error) => {
                remove_unpacked(&unpacked).await;
                return Err(error);
            }
        };
        let mut file = match fs::File::open(&unpacked).await {
            Ok(file) => file,
            Err(error) => {
                remove_unpacked(&unpacked).await;
                marked.give_up_unused().await;
                return Err(AppError::internal(format_args!(
                    "cannot open an unpacked archive entry: {error}"
                )));
            }
        };
        let written = marked.write(&mut file).await;
        drop(file);
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                remove_unpacked(&unpacked).await;
                return Err(error);
            }
        };
        let size = written.size();
        self.written.push(written);
        let reserved = if let Some(res) = &mut self.reservation {
            res.grow(size).await
        } else {
            match self.app.reserve_org_storage(size).await {
                Ok(res) => {
                    self.reservation = Some(res);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        };
        if let Err(error) = reserved {
            remove_unpacked(&unpacked).await;
            return Err(error);
        }
        let extraction = match extract_file_text_from_path_async(unpacked.clone(), size).await {
            Ok(extracted) => StoredTextExtraction::Completed(extracted),
            Err(error) => {
                tracing::warn!(%error, "staged import text extraction task failed; leaving unextracted");
                StoredTextExtraction::TransientFailure
            }
        };
        remove_unpacked(&unpacked).await;
        Ok(StoredStagedFile { size, extraction })
    }

    /// Takes back every file written: the import is given up.
    pub(super) async fn give_up(self) {
        if let Some(res) = self.reservation {
            res.release().await;
        }
        for place in self.written {
            place.give_up().await;
        }
        if let Some(dir) = self.dir {
            dir.remove().await;
        }
    }

    /// Lets every file written be: the transaction that recorded them, which took their
    /// marks away, is committed.
    pub(super) async fn settle(self) {
        for place in self.written {
            place.settled_in_transaction();
        }
        if let Some(res) = self.reservation {
            res.release().await;
        }
        if let Some(dir) = self.dir {
            dir.remove().await;
        }
    }
}

async fn remove_unpacked(unpacked: &Path) {
    if let Err(error) = fs::remove_file(unpacked).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %unpacked.display(), "could not remove staged archive entry");
    }
}

impl App {
    /// What an import does once its boards are committed and told of: files each board
    /// that is no template under the default category of each of its new members, and
    /// counts it. A sidebar that cannot file a board is no failure of the import, which
    /// is committed and would be made twice if its client were told to try again.
    pub(in crate::app) async fn file_and_count_imported(
        &self,
        containers: &[Container],
        members: &[ContainerMember],
    ) {
        let by_id: HashMap<&str, &Container> = containers
            .iter()
            .map(|container| (container.id.as_str(), container))
            .collect();
        for member in members {
            let Some(container) = by_id.get(member.container_id.as_str()) else {
                continue;
            };
            if container.is_template {
                continue;
            }
            if let Err(error) = self
                .add_containers_to_default_category(
                    &member.user_id,
                    &container.workspace_id,
                    std::slice::from_ref(&member.container_id),
                )
                .await
            {
                tracing::warn!(
                    container_id = %member.container_id,
                    user_id = %member.user_id,
                    %error,
                    "failed to add imported container to default sidebar category after commit"
                );
            }
        }
        for container in containers {
            self.metrics()
                .container_copied(ContainerWork::Import, counted_as(container.kind));
            if container.kind == ContainerKind::Course && !container.is_template {
                self.metrics().course_created(CourseSource::Import);
            }
        }
    }
}

/// The name of each file of a directory of an archive, by the name of its entry.
pub(super) type FileNames = HashMap<String, CleanFilename>;

/// What the board lines of a directory of an archive say of its files.
#[derive(Debug, Default)]
pub(super) struct ArchiveFiles {
    pub(super) names: FileNames,
    pub(super) missing: HashSet<String>,
}

pub(super) fn name_in(
    files: &HashMap<String, ArchiveFiles>,
    dir: &str,
    filename: &str,
) -> Result<CleanFilename, AppError> {
    if let Some(name) = files.get(dir).and_then(|said| said.names.get(filename)) {
        return Ok(name.clone());
    }
    CleanFilename::parse(filename).map_err(|unfit| {
        AppError::bad_request(format_args!("the archive entry {dir}/{filename:?} {unfit}"))
    })
}

pub(super) fn file_names_of(board: &Value) -> FileNames {
    let Some(names) = board.get("fileNames").and_then(Value::as_object) else {
        return FileNames::new();
    };
    let mut kept = FileNames::new();
    for (entry, name) in names {
        let Some(name) = name.as_str() else {
            continue;
        };
        let nfc_entry: String = entry.nfc().collect();
        match CleanFilename::parse(name) {
            Ok(name) if stored_extension(name.as_str()) == stored_extension(&nfc_entry) => {
                kept.insert(nfc_entry, name);
            }
            Ok(_) => {}
            Err(unfit) => {
                tracing::debug!(%unfit, "a name of fileNames is no file's; its entry's is kept");
            }
        }
    }
    kept
}

pub(super) fn missing_files_of(board: &Value) -> HashSet<String> {
    board
        .get("missingFiles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| name.nfc().collect())
        .collect()
}

pub(super) async fn check_native_unpacked_budget(
    zip: &Archive,
    largest_file: u64,
) -> Result<(), AppError> {
    let mut unpacked: u64 = 0;
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        let limit = entry_limit(&dir, &filename, largest_file);
        unpacked = unpacked.saturating_add(check_entry(zip, index, limit).await?);
        if unpacked > MAX_UNPACKED_BYTES {
            return Err(AppError::too_large(
                format_args!(
                    "the archive's entries unpack to more than {MAX_UNPACKED_BYTES} bytes"
                ),
                MAX_UNPACKED_BYTES,
            ));
        }
    }
    Ok(())
}
