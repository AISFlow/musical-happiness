//! The local-disk file backend.

use std::io::SeekFrom;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use futures_util::{StreamExt as _, TryStreamExt as _};
use tokio::fs;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};
use tokio_util::io::ReaderStream;

use super::{ObjectListing, OpenedFile, StorageError, StoredObject};
use crate::metrics::Metrics;

/// Files kept in a directory on the local disk, the `file_storage_path` setting.
///
/// A stored path such as `<organization>/<board>/<secret>` ([`fvoci_model::FileKey`]) is
/// that relative path under the directory, the same key as in a bucket.
#[derive(Debug, Clone)]
pub struct LocalFiles {
    root: PathBuf,
    /// What the operations are measured into ([`super::FileBackend::measured`]).
    pub(super) metrics: Metrics,
}

/// The directory under the root, in which files are written before they are renamed
/// into their place. No stored path begins with a dot.
pub const WRITING_DIR: &str = ".tmp/writing";

/// Writes everything `reader` yields to a new file at `path`, and returns the number of
/// bytes written.
async fn write_file(
    path: &Path,
    reader: &mut (dyn AsyncRead + Send + Unpin),
) -> std::io::Result<u64> {
    let mut file = fs::File::create(path).await?;
    let written = tokio::io::copy(reader, &mut file).await?;
    file.flush().await?;
    // On the disk before the rename makes it the file: after a power loss the name does
    // not point at nothing.
    file.sync_all().await?;
    Ok(written)
}

impl LocalFiles {
    /// Creates a backend rooted at `directory`. The directory is created on first write.
    pub fn new(directory: impl AsRef<Path>) -> Self {
        Self {
            root: directory.as_ref().to_path_buf(),
            metrics: Metrics::none(),
        }
    }

    /// The same backend, measuring its operations into `metrics`.
    pub(super) fn measured(self, metrics: Metrics) -> Self {
        Self { metrics, ..self }
    }

    /// Resolves a stored path to a path under the root.
    ///
    /// Only a normalized relative path is accepted ([`fvoci_model::is_storage_path`]).
    /// Absolute paths and `..` components are refused so no stored path can reach outside
    /// the root, and alternate spellings (`a//b`, `./a`) are refused so no two strings name
    /// the same file.
    fn resolve(&self, path: &str) -> Result<PathBuf, StorageError> {
        let relative = Path::new(path);
        let plain = fvoci_model::is_storage_path(path)
            && relative
                .components()
                .all(|component| matches!(component, Component::Normal(_)));
        if plain {
            Ok(self.root.join(relative))
        } else {
            Err(StorageError::InvalidPath(path.to_owned()))
        }
    }

    /// Writes `bytes` at `path` as every file is written, reads them back and removes
    /// them: whether the directory is one (or can be made) and the server may write,
    /// read and remove files in it. Returns what was read.
    pub(super) async fn check(
        &self,
        path: &str,
        mut bytes: &[u8],
    ) -> Result<Vec<u8>, StorageError> {
        match fs::metadata(&self.root).await {
            Ok(metadata) if !metadata.is_dir() => {
                return Err(StorageError::Config(
                    "file_storage_path is not a directory".to_owned(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        // A new file is placed as every write places one, under a name of its own.
        let fresh = format!("{path}.{}", crate::auth::secret::new_secret());
        self.store(&fresh, &mut &bytes[..], Placing::New).await?;
        self.delete(&fresh).await?;
        // The one write that replaces: a probe left by a check that stopped half-way, or
        // one of another server's at the same time, is written over.
        self.store(path, &mut bytes, Placing::Replace).await?;
        let read = fs::read(self.resolve(path)?).await;
        // Removed also when it could not be read.
        let removed = self.delete(path).await;
        let read = read?;
        removed?;
        Ok(read)
    }

    pub(super) async fn put_bytes(
        &self,
        path: &str,
        bytes: bytes::Bytes,
    ) -> Result<(), StorageError> {
        let mut cursor = std::io::Cursor::new(bytes);
        self.write(path, &mut cursor).await?;
        Ok(())
    }

    /// Puts `bytes` at `path`, replacing any file there ([`super::FileBackend::replace`]).
    #[cfg(feature = "test-util")]
    pub(super) async fn replace(
        &self,
        path: &str,
        bytes: bytes::Bytes,
    ) -> Result<(), StorageError> {
        let mut cursor = std::io::Cursor::new(bytes);
        self.store(path, &mut cursor, Placing::Replace).await?;
        Ok(())
    }

    /// Stores what `reader` yields at `path`, where no file may be but one of the same
    /// bytes.
    pub(super) async fn write(
        &self,
        path: &str,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<u64, StorageError> {
        self.store(path, reader, Placing::New).await
    }

    /// Stores what `reader` yields at `path`, placed as `placing` says.
    async fn store(
        &self,
        path: &str,
        reader: &mut (dyn AsyncRead + Send + Unpin),
        placing: Placing,
    ) -> Result<u64, StorageError> {
        let target = self.resolve(path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await?;
        }
        // The file is written under the root and moved into its place, which on one
        // file system is atomic: a reader never finds half a file, and a write that fails
        // leaves nothing at the path. What a crash leaves is in WRITING_DIR, which the
        // server empties when it starts.
        let writing = self.root.join(WRITING_DIR);
        fs::create_dir_all(&writing).await?;
        let partial = writing.join(crate::auth::secret::new_secret());
        let written = match write_file(&partial, reader).await {
            Ok(written) => match place(&partial, &target, placing).await {
                Ok(()) => Ok(written),
                // The file an earlier write of these bytes made is the write done, as on
                // the object store: a writer whose record failed sends its file again.
                Err(error) if is_held(&error, &partial, &target).await => Ok(written),
                Err(error) => Err(refused_place(error, path)),
            },
            Err(error) => Err(StorageError::Io(error)),
        };
        // A file linked into its place leaves its name in WRITING_DIR behind.
        match fs::remove_file(&partial).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(%error, "a partial file could not be removed"),
        }
        written
    }

    pub(super) async fn size(&self, path: &str) -> Result<Option<u64>, StorageError> {
        match fs::metadata(self.resolve(path)?).await {
            Ok(metadata) if metadata.is_file() => Ok(Some(metadata.len())),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Opens the file at `path`, of `range` or the whole, with its length from the
    /// metadata of the file opened.
    pub(super) async fn open(
        &self,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Result<OpenedFile, StorageError> {
        let mut file = fs::File::open(self.resolve(path)?)
            .await
            .map_err(|error| not_found_or_io(error, path))?;
        let size = file.metadata().await?.len();
        let stream = match range {
            None => ReaderStream::new(file).map_err(StorageError::from).boxed(),
            Some(range) => {
                file.seek(SeekFrom::Start(range.start)).await?;
                let length = range.end.saturating_sub(range.start);
                ReaderStream::new(file.take(length))
                    .map_err(StorageError::from)
                    .boxed()
            }
        };
        let etag = None;
        Ok(OpenedFile { stream, size, etag })
    }

    /// Copies the file at `from` to `to`, where no file may be.
    pub(super) async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let source = self.resolve(from)?;
        let mut file = fs::File::open(source)
            .await
            .map_err(|error| not_found_or_io(error, from))?;
        self.write(to, &mut file).await?;
        Ok(())
    }

    pub(super) async fn delete(&self, path: &str) -> Result<(), StorageError> {
        match fs::remove_file(self.resolve(path)?).await {
            Ok(()) => Ok(()),
            // What is gone is deleted.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StorageError::Io(error)),
        }
    }

    pub(super) fn list(&self) -> ObjectListing {
        let walk = Walk {
            root: self.root.clone(),
            directories: vec![String::new()],
            entries: None,
        };
        futures_util::stream::unfold(walk, |mut walk| async move {
            let next = walk.next().await.transpose()?;
            Some((next, walk))
        })
        .boxed()
    }

    /// Moves the file at `from` to `to`, where no file may be: linked at its new name,
    /// which no file may hold, then unlinked from the old.
    pub(super) async fn rename(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let (source, target) = (self.resolve(from)?, self.resolve(to)?);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await?;
        }
        link_new(&source, &target, fs::hard_link)
            .await
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => StorageError::AlreadyExists(to.to_owned()),
                _ => not_found_or_io(error, from),
            })?;
        // Gone already where it was moved rather than linked.
        match fs::remove_file(source).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// A walk through the files under the root, a directory at a time: the directories
/// still to read, by their path under the root, and the one being read.
struct Walk {
    root: PathBuf,
    directories: Vec<String>,
    entries: Option<(String, fs::ReadDir)>,
}

impl Walk {
    /// The next file, or `None` once every directory was read.
    async fn next(&mut self) -> Result<Option<StoredObject>, StorageError> {
        loop {
            let Some((directory, entries)) = &mut self.entries else {
                let Some(directory) = self.directories.pop() else {
                    return Ok(None);
                };
                let entries = match fs::read_dir(self.root.join(&directory)).await {
                    Ok(entries) => entries,
                    // The root before the first write, or a directory gone meanwhile.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    // A directory under the root the server may not read (a volume's
                    // `lost+found`) holds none of its files.
                    Err(error) if !directory.is_empty() => {
                        tracing::warn!(%error, directory, "a directory under the files could not be read");
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                self.entries = Some((directory, entries));
                continue;
            };
            let Some(entry) = entries.next_entry().await? else {
                self.entries = None;
                continue;
            };
            // A name that is no text names no stored file: no record can name it.
            let Ok(name) = entry.file_name().into_string() else {
                tracing::warn!(directory, "a file whose name is no text is left out");
                continue;
            };
            let path = if directory.is_empty() {
                name.clone()
            } else {
                format!("{directory}/{name}")
            };
            // An entry removed since it was read, as by the housekeeping, is gone.
            let kind = match entry.file_type().await {
                Ok(kind) => kind,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if kind.is_dir() {
                // The files being written and the temporary files are no stored files.
                if !(directory.is_empty() && name.starts_with('.')) {
                    self.directories.push(path);
                }
            } else if kind.is_file() {
                let modified = match entry.metadata().await {
                    Ok(metadata) => metadata.modified()?,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                let since_epoch = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                return Ok(Some(StoredObject {
                    path,
                    modified_at: i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX),
                }));
            }
        }
    }
}

/// How a file written aside is put in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placing {
    /// Linked at its name, which fails if a file is there: a new file never replaces one.
    New,
    /// Renamed over whatever is there.
    Replace,
}

/// Puts the file written at `partial` in its place `target`.
async fn place(partial: &Path, target: &Path, placing: Placing) -> std::io::Result<()> {
    match placing {
        Placing::New => link_new(partial, target, fs::hard_link).await,
        Placing::Replace => fs::rename(partial, target).await,
    }
}

/// Gives the file at `from` the name `to`, which no file may hold, with `link`: a hard
/// link, which leaves `from` too. On a file system that makes none (FAT, exFAT, a name on
/// another device), `to` is created where none is, which only one writer can, and `from`
/// renamed over that empty file of its own, which moves it.
async fn link_new<F, Fut>(from: &Path, to: &Path, link: F) -> std::io::Result<()>
where
    F: FnOnce(PathBuf, PathBuf) -> Fut,
    Fut: Future<Output = std::io::Result<()>>,
{
    use std::io::ErrorKind;
    match link(from.to_owned(), to.to_owned()).await {
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::Unsupported | ErrorKind::PermissionDenied | ErrorKind::CrossesDevices
            ) =>
        {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)
                .await?;
            let moved = fs::rename(from, to).await;
            if moved.is_err()
                && let Err(error) = fs::remove_file(to).await
            {
                tracing::warn!(%error, "an empty file made to hold a name could not be removed");
            }
            moved
        }
        linked => linked,
    }
}

/// The error of a file that could not be put in its place at `path`.
/// Whether `error` refused a new file for the one at `target`, and that one is `partial`
/// byte for byte. (Where no hard links are made, a file being placed is empty for a
/// moment: only an empty file could be taken for it.)
async fn is_held(error: &std::io::Error, partial: &Path, target: &Path) -> bool {
    error.kind() == std::io::ErrorKind::AlreadyExists
        && same_bytes(partial, target).await.unwrap_or(false)
}

/// Whether the files at `one` and `other` hold the same bytes.
async fn same_bytes(one: &Path, other: &Path) -> std::io::Result<bool> {
    let (mut one, mut other) = (fs::File::open(one).await?, fs::File::open(other).await?);
    if one.metadata().await?.len() != other.metadata().await?.len() {
        return Ok(false);
    }
    let (mut ours, mut theirs) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    loop {
        let read = one.read(&mut ours).await?;
        if read == 0 {
            return Ok(true);
        }
        other.read_exact(&mut theirs[..read]).await?;
        if ours[..read] != theirs[..read] {
            return Ok(false);
        }
    }
}

fn refused_place(error: std::io::Error, path: &str) -> StorageError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        StorageError::AlreadyExists(path.to_owned())
    } else {
        StorageError::Io(error)
    }
}

fn not_found_or_io(error: std::io::Error, path: &str) -> StorageError {
    if error.kind() == std::io::ErrorKind::NotFound {
        StorageError::NotFound(path.to_owned())
    } else {
        StorageError::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::path::PathBuf;

    use tokio::fs;

    use super::link_new;

    /// On a file system that makes no hard links (FAT, exFAT), a new file still takes a
    /// free name, and still never replaces the file of a name taken.
    #[tokio::test]
    async fn a_new_file_takes_its_name_where_no_hard_links_are_made() {
        let dir =
            std::env::temp_dir().join(format!("fvoci-links-{}", crate::auth::secret::new_secret()));
        fs::create_dir_all(&dir).await.expect("a directory");
        let (first, second, name) = (dir.join("first"), dir.join("second"), dir.join("name"));
        fs::write(&first, b"first").await.expect("written");
        fs::write(&second, b"second").await.expect("written");
        let no_links = |_: PathBuf, _: PathBuf| async {
            Err(std::io::Error::from(ErrorKind::PermissionDenied))
        };

        link_new(&first, &name, no_links)
            .await
            .expect("a free name is taken");
        let refused = link_new(&second, &name, no_links)
            .await
            .expect_err("a name taken is refused");

        assert_eq!(refused.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&name).await.expect("read"), b"first");
        assert!(
            fs::metadata(&second).await.is_ok(),
            "the refused file is left"
        );
        fs::remove_dir_all(&dir).await.expect("removed");
    }
}
