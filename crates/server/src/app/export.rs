//! Exporting boards and wikis to the native `.fvoci` archive format of version 1.
//!
//! An archive is a ZIP holding `version.json` and, per container, a directory with a
//! `container.jsonl` and the container's files. Each line of `container.jsonl` is a
//! container, a block, a member, or a course schedule as the contract has them
//! (`contracts/openapi.json`), bodies included; the files are those the blocks show, those
//! of the images and file blocks of bodies among them. A container's line also carries
//! `fileNames`: the name each of its files was uploaded with, by its entry (`entries`),
//! which a file block shows; and `missingFiles`: the entries of the files the blocks show
//! that were not there to be written, which are not in the archive. An import gives the files it stores
//! those names, and stores none of the missing ones.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use futures_util::StreamExt as _;
use fvoci_model::{ArchiveHeader, Block, Container, ContainerKind};
use serde::Serialize;
use tokio::fs;
use unicode_normalization::UnicodeNormalization as _;

use super::container_copies::counted_as;
use super::doomed::Doomed;
use super::{App, Slot};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing};
use crate::metrics::ContainerWork;

mod entries;
mod writer;

use entries::Entries;
pub(super) use entries::is_stored_name;
#[cfg(feature = "test-util")]
pub(crate) use writer::ArchivePause;
pub use writer::{ArchiveStep, Release};
pub(crate) use writer::{ArchiveWriter, Budget};

/// The archive format version this server writes. An archive's lines carry when each
/// container and block was made, and an import does not read it back: what it brings is
/// made at the import, as the store makes every new row. An import that kept those times
/// would read archives otherwise than this version promises, and takes a new version.
pub(super) const ARCHIVE_VERSION: i64 = 1;

/// A container's line of an archive: the container, and the name each of its files was
/// uploaded with, by its stored name (`fileNames`, left out when there is none).
#[derive(Serialize)]
struct ArchivedContainer<'a> {
    #[serde(flatten)]
    container: &'a Container,
    #[serde(rename = "fileNames", skip_serializing_if = "BTreeMap::is_empty")]
    file_names: BTreeMap<String, String>,
    /// The stored names of the files the blocks show that the export did not find.
    #[serde(rename = "missingFiles", skip_serializing_if = "Vec::is_empty")]
    missing_files: Vec<String>,
}

/// A course's shared schedule line in `container.jsonl`. Personal `unit_progress` rows
/// (`completed_at`, personal `planned_date`, `last_position`) are never exported.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchivedCourseSchedule<'a> {
    container_id: &'a str,
    start_date: &'a str,
    target_date: &'a str,
    study_days: u8,
}

/// The directory of the temporary directory exports are written in.
pub(crate) const EXPORTS_DIR: &str = "exports";

/// An archive written to a temporary file, ready to be sent. The file is removed when
/// this is dropped.
#[derive(Debug)]
pub struct ExportedArchive {
    /// The archive, read from its start.
    pub file: fs::File,
    /// Its size in bytes.
    pub size: u64,
    /// Where the file is; held only to remove it. After `file`, so that the file is
    /// closed before it is removed.
    _path: Doomed,
}

impl ExportedArchive {
    /// An archive in the file at `path`, open from its start, of `size` bytes.
    pub(crate) fn new(file: fs::File, size: u64, path: Doomed) -> Self {
        Self {
            file,
            size,
            _path: path,
        }
    }

    /// Closes the file and removes it, and waits for that.
    pub(crate) async fn remove(self) {
        let Self {
            file, _path: path, ..
        } = self;
        drop(file);
        path.remove().await;
    }
}

impl App {
    /// Builds an archive of the given boards in a temporary file
    /// and returns it open.
    ///
    /// Each board is written with its blocks and members; a file a block shows is added
    /// if it exists, and named in the board's `missingFiles` if it does not.
    /// The file stays in its directory while it is sent and is removed with the
    /// [`ExportedArchive`] (sent, given up, or the client gone); what a stopped server
    /// leaves is removed when it starts again.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if a board does not exist, or a server error if the
    /// archive cannot be written.
    pub async fn export_archive(
        &self,
        workspace_id: &str,
        container_ids: &[String],
    ) -> Result<ExportedArchive, AppError> {
        Ok(self
            .export_archive_holding(workspace_id, container_ids, None)
            .await?
            .0)
    }

    /// [`App::export_archive`] under the export slot `slot`: the writer holds it, so an
    /// export that fails or is dropped lets it go only once its file is gone, and it
    /// comes back with the archive.
    ///
    /// # Errors
    ///
    /// As [`App::export_archive`].
    pub async fn export_archive_holding(
        &self,
        workspace_id: &str,
        container_ids: &[String],
        slot: Option<Slot>,
    ) -> Result<(ExportedArchive, Option<Slot>), AppError> {
        let mut containers = Vec::with_capacity(container_ids.len());
        for id in container_ids {
            self.write_container_bodies(id).await?;
            containers.push(self.store().get_container(id).await.map_err(|error| {
                AppError::from(error).context(format_args!("could not fetch board {id}"))
            })?);
        }

        let mut writer = self.new_archive("fvoci", slot).await?;
        self.write_archive(&mut writer, workspace_id, &containers)
            .await?;
        let archive = writer.open().await?;
        // Counted once the archive is there to be sent, whatever becomes of its download.
        for container in &containers {
            self.metrics()
                .container_copied(ContainerWork::Export, counted_as(container.kind));
        }
        Ok((archive, writer.take_slot()))
    }

    /// The temporary directory exports are written in.
    pub(super) fn exports_dir(&self) -> PathBuf {
        self.config().tmp_dir().join(EXPORTS_DIR)
    }

    /// A writer of a new archive file of an export, with `extension`, in the temporary
    /// directory of exports, holding the export's `slot`. The file is removed however the
    /// export ends, also when its request is dropped meanwhile: it stays while it is sent,
    /// and goes with the archive; the slot is held until then.
    pub(super) async fn new_archive(
        &self,
        extension: &str,
        slot: Option<Slot>,
    ) -> Result<ArchiveWriter, AppError> {
        let mut writer = ArchiveWriter::new();
        if let Some(slot) = slot {
            writer.hold_slot(slot);
        }
        #[cfg(feature = "test-util")]
        writer.pause(self.personal_exports().take_archive_pause());
        writer.create(self.exports_dir(), extension).await?;
        Ok(writer)
    }

    /// Writes the archive of `containers` with `writer`, and ends it.
    async fn write_archive(
        &self,
        writer: &mut ArchiveWriter,
        workspace_id: &str,
        containers: &[Container],
    ) -> Result<(), AppError> {
        writer.start_entry("version.json").await?;
        let header = ArchiveHeader {
            version: ARCHIVE_VERSION,
            date: now_millis(),
        };
        let bytes = serde_json::to_vec(&header).map_err(|error| {
            AppError::internal(format_args!("cannot write archive header: {error}"))
        })?;
        writer.write(&bytes).await?;
        for container in containers {
            self.write_container(writer, container, workspace_id)
                .await?;
        }
        writer.finish().await
    }

    /// Writes one container's directory: its files, then its `container.jsonl`, which names
    /// the files that were not there to be written.
    async fn write_container(
        &self,
        writer: &mut ArchiveWriter,
        container: &Container,
        workspace_id: &str,
    ) -> Result<(), AppError> {
        // An archive line is a block as the contract has it, which shows no number a
        // card template keeps.
        let stored = self.blocks_for_container(&container.id).await?;
        let mut blocks: Vec<Block> = stored.into_iter().map(Block::outward).collect();
        // Two blocks may name the same file: it is written once, under an entry of its own
        // that every system takes, which the blocks are pointed at ([`Entries`]).
        let entries = Entries::of(&blocks);
        entries.point(&mut blocks);
        let mut written = Vec::new();
        let mut missing_files = Vec::new();
        for (filename, entry) in entries.iter() {
            let path = format!("{}/{entry}", container.id);
            if self
                .write_file(writer, &container.id, filename, &path)
                .await?
            {
                written.push(filename.to_owned());
            } else {
                missing_files.push(entry.to_owned());
            }
        }
        if !missing_files.is_empty() {
            tracing::warn!(
                workspace_id,
                container_id = container.id,
                missing = ?missing_files,
                "files the blocks show are missing from the export"
            );
        }
        let file_names = entries.keyed(self.file_names(&container.id, &written).await?);
        let archived = ArchivedContainer {
            container,
            file_names,
            missing_files,
        };
        writer
            .start_entry(&format!("{}/container.jsonl", container.id))
            .await?;
        writer.write_line("container", &archived).await?;
        for block in &blocks {
            writer.write_line("block", block).await?;
        }
        if container.kind == ContainerKind::Course
            && let Some(schedule) = self.store().get_course_schedule(&container.id).await?
        {
            let line = ArchivedCourseSchedule {
                container_id: &container.id,
                start_date: &schedule.start_date,
                target_date: &schedule.target_date,
                study_days: schedule.study_days,
            };
            writer.write_line("courseSchedule", &line).await?;
        }

        for member in self.present_members_for_container(&container.id).await? {
            writer.write_line("containerMember", &member).await?;
        }
        Ok(())
    }

    /// The name each of `files` of the board was uploaded with, by its stored name; a file
    /// without a record is left out. Loaded in a single query (`1.2.5`).
    async fn file_names(
        &self,
        container_id: &str,
        files: &[String],
    ) -> Result<BTreeMap<String, String>, AppError> {
        if files.is_empty() {
            return Ok(BTreeMap::new());
        }
        let wanted: HashSet<&str> = files.iter().map(String::as_str).collect();
        let records = self.store().get_files_of_container(container_id).await?;
        let mut names = BTreeMap::new();
        for record in records {
            if wanted.contains(record.stored_name.as_str()) {
                names.insert(record.stored_name, record.name.nfc().collect());
            }
        }
        Ok(names)
    }

    /// Writes the file `filename` of the board as the entry `entry` of the archive, and
    /// returns whether it did: a file without a record or without its object gets no
    /// entry.
    pub(super) async fn write_file(
        &self,
        writer: &mut ArchiveWriter,
        container_id: &str,
        filename: &str,
        entry: &str,
    ) -> Result<bool, AppError> {
        let opened = self.open_stored_file(container_id, filename).await;
        // Gone between the lookup and the read, as when it is collected meanwhile.
        let Some(mut stream) = opened.found()?.flatten() else {
            return Ok(false);
        };
        writer.start_entry(entry).await?;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|error| AppError::internal(format_args!("cannot read file: {error}")))?;
            writer.write(&chunk).await?;
        }
        Ok(true)
    }
}

/// The day (UTC) of `millis`, milliseconds since the Unix epoch: `YYYY-MM-DD`.
pub(crate) fn utc_day(millis: i64) -> String {
    let (year, month, day) = civil_date(millis.div_euclid(86_400_000));
    format!("{year:04}-{month:02}-{day:02}")
}

/// The moment `millis` in UTC, to the second: `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn utc(millis: i64) -> String {
    let seconds = millis.div_euclid(1000).rem_euclid(86_400);
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        utc_day(millis),
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The year, month and day of the day `days` after 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}
