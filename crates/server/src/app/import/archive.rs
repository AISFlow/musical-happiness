//! Reading the zip archive of an import: an archive opened once and read at positions by
//! every task that unpacks an entry, its entries counted and named before anything is
//! read, each read no larger than its limit.

use std::borrow::Cow;
use std::io::{self, Read, Seek, SeekFrom, Write as _};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;

use super::super::export::ARCHIVE_VERSION;
use super::zip_name::{EntryName, EntryPath, Unmarked, entry_name as decoded_name};
use super::{MAX_ENTRIES, MAX_JSONL_BYTES, MAX_VERSION_BYTES};
use crate::error::{AppError, ErrorKind, Reason};
pub(super) use crate::file_text::zip_guard::count_central_headers;
use crate::file_text::zip_guard::{self, ZipGuardError};
#[cfg(test)]
pub(super) use crate::file_text::zip_guard::{CENTRAL_HEADER, SCAN_CHUNK_BYTES};
use fvoci_model::ArchiveHeader;

/// The archive as it is read while it is imported, with how the names that bit 11 does
/// not mark are read, decided once for all of them ([`Unmarked`]). Cloning it copies no
/// content.
#[derive(Debug, Clone)]
pub(crate) struct Archive {
    zip: zip::ZipArchive<SharedFile>,
    unmarked: Unmarked,
}

impl Archive {
    /// `zip`, whose names are read as its names say ([`Unmarked::of`]).
    pub(super) fn new(zip: zip::ZipArchive<SharedFile>) -> Self {
        let unmarked = Unmarked::of(zip.file_names_raw());
        Self { zip, unmarked }
    }

    /// How the names that bit 11 does not mark are read.
    pub(super) fn unmarked(&self) -> Unmarked {
        self.unmarked
    }
}

impl Deref for Archive {
    type Target = zip::ZipArchive<SharedFile>;

    fn deref(&self) -> &Self::Target {
        &self.zip
    }
}

impl DerefMut for Archive {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.zip
    }
}

/// A file read at positions of its own: each clone has its own position over the one
/// open file, so that the archive can be cloned into each task that reads an entry.
#[derive(Debug, Clone)]
pub(crate) struct SharedFile {
    file: Arc<std::fs::File>,
    len: u64,
    position: u64,
    /// Cumulative raw bytes read through this handle (and its clones), used by the
    /// external bundle reader to verify actual compressed bytes read rather than trusting
    /// spoofable ZIP `compressed_size` headers.
    bytes_read: Arc<AtomicU64>,
}

impl SharedFile {
    /// Creates a position-independent reader over `file` of `len` bytes starting at offset 0.
    pub(super) fn new(file: Arc<std::fs::File>, len: u64) -> Self {
        Self {
            file,
            len,
            position: 0,
            bytes_read: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Resets this handle's read position back to the start of the file.
    pub(super) fn rewind_start(&mut self) {
        self.position = 0;
    }

    /// Returns an independent clone with a fresh per-reader byte counter sharing the
    /// underlying open file descriptor.
    pub(super) fn with_fresh_counter(&self) -> (Self, Arc<AtomicU64>) {
        let counter = Arc::new(AtomicU64::new(0));
        let cloned = Self {
            file: Arc::clone(&self.file),
            len: self.len,
            position: self.position,
            bytes_read: Arc::clone(&counter),
        };
        (cloned, counter)
    }
}

impl Read for SharedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.position)?;
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.position)?;
        #[cfg(not(any(unix, windows)))]
        compile_error!("an archive is read at positions, which unix and windows have");
        let read_u64 = u64::try_from(read).unwrap_or(u64::MAX);
        self.position = self.position.saturating_add(read_u64);
        self.bytes_read.fetch_add(read_u64, Ordering::Relaxed);
        Ok(read)
    }
}

impl Seek for SharedFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let position = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => self.len.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a seek before the start")
        })?;
        Ok(self.position)
    }
}

/// Opens a staged import file from disk, mapping a concurrent removal (`NotFound`) to
/// `404` (`upload`) instead of a 500 internal error.
pub(crate) fn open_import_file(path: &Path, context: &str) -> Result<std::fs::File, AppError> {
    std::fs::File::open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            AppError::not_found("upload")
        } else {
            AppError::internal(format_args!("{context}: {error}"))
        }
    })
}

/// Opens the archive in the file at `path` and reads its directory, off the runtime's
/// workers.
pub(crate) async fn open_archive(path: &Path) -> Result<Archive, AppError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let file = open_import_file(&path, "cannot open the archive")?;
        let len = file
            .metadata()
            .map_err(|error| AppError::internal(format_args!("cannot read the archive: {error}")))?
            .len();
        let mut file = SharedFile::new(Arc::new(file), len);
        // Walk the archive's EOCD/Zip64 metadata and actual central-directory headers
        // before `ZipArchive::new` allocates any entry table, avoiding false refusals on
        // stored payloads that contain `PK\x01\x02` signatures.
        check_declared_eocd_entries(&mut file, len, MAX_ENTRIES, |_| too_many_entries())?;
        file.position = 0;
        zip::ZipArchive::new(file)
            .map(Archive::new)
            .map_err(|error| zip_error(&error))
    })
    .await
    .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))?
}

/// Maps a [`zip::result::ZipError`] to a sanitized client-facing 400 error without
/// leaking internal parser messages.
pub(super) fn zip_error(error: &zip::result::ZipError) -> AppError {
    use zip::result::ZipError;
    let detail = match error {
        ZipError::UnsupportedArchive(_) => "zip: unsupported archive feature",
        ZipError::FileNotFound => "zip: archive entry not found",
        ZipError::InvalidPassword => "zip: encrypted archive entries are not supported",
        ZipError::Io(_) => "zip: archive could not be read",
        _ => "zip: invalid archive",
    };
    AppError::bad_request(detail)
}

/// Inspects the EOCD (and Zip64 EOCD if present) before `ZipArchive::new` runs so a
/// spoofed declared entry count cannot pre-allocate a huge central-directory `Vec` or
/// bypass `max_entries` (`H-5`).
pub(super) fn check_declared_eocd_entries(
    reader: &mut SharedFile,
    file_len: u64,
    max_entries: u64,
    on_too_many: impl FnOnce(u64) -> AppError,
) -> Result<(), AppError> {
    zip_guard::check_declared_eocd_entries(reader, file_len, max_entries).map_err(|error| {
        match error {
            ZipGuardError::TooManyEntries { max_entries, .. } => on_too_many(max_entries),
            ZipGuardError::EntryCountMismatch => {
                AppError::bad_request("zip: central directory entry count mismatch")
            }
            ZipGuardError::InvalidArchive => AppError::bad_request("zip: invalid archive"),
            ZipGuardError::Io(io_err) => {
                AppError::internal(format_args!("cannot read the archive: {io_err}"))
            }
        }
    })
}

/// The refusal of an archive of more than [`MAX_ENTRIES`] entries.
pub(crate) fn too_many_entries() -> AppError {
    AppError::too_large(
        format_args!("the archive has more than {MAX_ENTRIES} entries"),
        MAX_ENTRIES,
    )
}

/// The most an entry may unpack to: a `container.jsonl`, the archive's `version.json`
/// (the one at its root), or a file, which is held to the limit of an upload.
pub(super) fn entry_limit(dir: &str, filename: &str, largest_file: u64) -> u64 {
    match filename {
        "container.jsonl" => MAX_JSONL_BYTES,
        "version.json" if dir == "." => MAX_VERSION_BYTES,
        _ => largest_file,
    }
}

/// Returns the cleaned directory and the base file name of an archive entry, without
/// reading its content: its name read as every archive's is ([`decoded_name`]).
pub(crate) fn entry_name(zip: &Archive, index: usize) -> Result<(String, String), AppError> {
    Ok(split_entry_name(&read_name(zip, index)?.path))
}

/// The path of an archive entry, `{dir}/{filename}` of [`entry_name`], with the name it was
/// written with: what a refusal names it by.
pub(crate) fn entry_path(zip: &Archive, index: usize) -> Result<EntryPath, AppError> {
    let name = read_name(zip, index)?;
    let (dir, filename) = split_entry_name(&name.path);
    Ok(EntryPath::default().join(format!("{dir}/{filename}"), &name))
}

fn read_name(zip: &Archive, index: usize) -> Result<EntryName, AppError> {
    let entry = zip
        .by_index_data(index)
        .map_err(|_| AppError::bad_request("invalid archive entry"))?;
    decoded_name(entry.name_raw(), entry.flags().as_u16(), zip.unmarked)
        .map_err(|_| AppError::bad_request("invalid archive entry name"))
}

/// Reads the content of an archive entry, at most `limit` bytes of it. Decompression is
/// done off the runtime's workers, which it would hold up.
pub(super) async fn read_entry(zip: &Archive, index: usize, limit: u64) -> Result<Bytes, AppError> {
    let mut zip = zip.clone();
    tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        decompress(&mut zip, index, limit, &mut bytes)?;
        Ok(Bytes::from(bytes))
    })
    .await
    .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))?
}

/// Unpacks an archive entry, at most `limit` bytes of it, into the file `to`, off the
/// runtime's workers.
pub(super) async fn unpack_entry(
    zip: &Archive,
    index: usize,
    limit: u64,
    to: &Path,
) -> Result<(), AppError> {
    let mut zip = zip.clone();
    let to = to.to_owned();
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::create(&to).map_err(|error| {
            AppError::internal(format_args!("cannot unpack an archive entry: {error}"))
        })?;
        let mut out = io::BufWriter::new(file);
        decompress(&mut zip, index, limit, &mut out)?;
        out.flush().map_err(|error| {
            AppError::internal(format_args!("cannot unpack an archive entry: {error}"))
        })
    })
    .await
    .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))?
}

/// Reads an archive entry through without keeping it, as [`read_entry`] would read it:
/// its checksum and its bound are checked. Returns how much it unpacks to.
pub(super) async fn check_entry(zip: &Archive, index: usize, limit: u64) -> Result<u64, AppError> {
    let mut zip = zip.clone();
    tokio::task::spawn_blocking(move || decompress(&mut zip, index, limit, &mut io::sink()))
        .await
        .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))?
}

/// Decompresses an archive entry into `out`, at most `limit` bytes of it, and returns
/// how many. The reader checks the entry's checksum when it reaches the end.
pub(super) fn decompress(
    zip: &mut Archive,
    index: usize,
    limit: u64,
    out: &mut impl io::Write,
) -> Result<u64, AppError> {
    let mut entry = zip.by_index(index).map_err(|error| zip_error(&error))?;
    let name = entry.name().map_or_default(Cow::into_owned);
    let read = io::copy(&mut entry.by_ref().take(limit.saturating_add(1)), out)
        .map_err(|_| AppError::bad_request("cannot read archive entry"))?;
    if read > limit {
        return Err(AppError::too_large(
            format_args!("the archive entry {name} unpacks to more than {limit} bytes"),
            limit,
        )
        .with_reason(Reason::ArchiveEntryTooLarge));
    }
    Ok(read)
}

/// Splits an archive entry name into its normalized directory and its base file name.
/// The directory is only ever a map key, and the file name never has a path separator,
/// so a `..` segment in the name cannot escape the storage root.
pub(super) fn split_entry_name(name: &str) -> (String, String) {
    match name.rsplit_once('/') {
        Some((dir, filename)) => (clean_dir(dir), filename.to_owned()),
        None => (".".to_owned(), name.to_owned()),
    }
}

/// Normalises a directory path lexically: drops empty and `.` segments, and resolves
/// `..` against the segment before it (keeping a leading `..` that has none). The
/// result is used only as a map key.
pub(super) fn clean_dir(dir: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for segment in dir.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(&last) if last != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Reads and verifies `version.json` at the root of a native archive.
pub(crate) async fn verify_native_header(zip: &Archive) -> Result<(), AppError> {
    let version = (0..zip.len())
        .map(|index| entry_name(zip, index).map(|name| (index, name)))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|(_, (dir, filename))| dir == "." && filename == "version.json")
        .map(|(index, _)| index)
        .ok_or_else(|| {
            AppError::bad_request(format_args!(
                "the archive has no version.json; this server reads version {ARCHIVE_VERSION}"
            ))
        })?;
    let version = read_entry(zip, version, MAX_VERSION_BYTES)
        .await
        .map_err(|error| {
            if error.kind() == ErrorKind::PayloadTooLarge {
                AppError::bad_request("version.json is not that of an archive")
            } else {
                error
            }
        })?;
    let header: ArchiveHeader = serde_json::from_slice(&version).map_err(|error| {
        AppError::bad_request(format_args!("cannot parse version.json: {error}"))
    })?;
    if header.version == ARCHIVE_VERSION {
        Ok(())
    } else {
        Err(AppError::bad_request(format_args!(
            "unsupported archive version; got {}, want {ARCHIVE_VERSION}",
            header.version
        )))
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::new_id;

    use super::{MAX_ENTRIES, open_archive};
    use crate::app::doomed::Doomed;
    use crate::app::import::bundle::SafeBundle;
    use crate::app::import::summary::BundleLimits;
    use crate::error::{ErrorKind, Reason};
    use crate::file_text::zip_guard::tests::build_crafted_zip64_inflated_eocd;

    #[tokio::test]
    async fn too_many_entries_reason_differs_between_native_archive_and_bundle() {
        let dir = std::env::temp_dir().join(format!("fvoci-archive-reason-{}", new_id()));
        std::fs::create_dir_all(&dir).expect("create tempdir");
        let _cleanup = Doomed::directory(dir.clone());
        let zip_path = dir.join("over-limit.zip");
        // Zero `PK\x01\x02` headers so both `open_archive` and `SafeBundle::open` hit
        // `check_declared_eocd_entries`'s `TooManyEntries` path.
        let bomb = build_crafted_zip64_inflated_eocd(MAX_ENTRIES + 1);
        std::fs::write(&zip_path, &bomb).expect("write crafted zip");

        let native_err = open_archive(&zip_path)
            .await
            .expect_err("native open_archive must reject archive over MAX_ENTRIES");
        assert_eq!(native_err.kind(), ErrorKind::PayloadTooLarge);
        assert_eq!(native_err.status(), 413);
        assert_eq!(
            native_err.reason(),
            None,
            "native open_archive must omit Reason so imports API preserves problem shape"
        );

        let bundle_err = SafeBundle::open(&zip_path, &dir, BundleLimits::default())
            .await
            .expect_err("bundle open must reject archive over max_entries");
        assert_eq!(bundle_err.kind(), ErrorKind::PayloadTooLarge);
        assert_eq!(bundle_err.status(), 413);
        assert_eq!(
            bundle_err.reason(),
            Some(Reason::ArchiveTooLarge),
            "bundle open must preserve Reason::ArchiveTooLarge"
        );
    }
}
