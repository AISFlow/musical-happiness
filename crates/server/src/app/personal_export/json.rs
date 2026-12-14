//! JSON in the member's own download: values written whole, and arrays written an item
//! at a time as their pages are read; every string in NFC, as the manifest says.

use std::future::Future;
use std::io::SeekFrom;
use std::path::PathBuf;

use serde::Serialize;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _, BufWriter};
use unicode_normalization::{IsNormalized, UnicodeNormalization as _, is_nfc_quick};

use crate::app::doomed::Doomed;
use crate::app::export::ArchiveWriter;
use crate::auth::secret::new_secret;
use crate::error::AppError;

/// `value` as compact JSON, its strings in NFC. The text is normalized whole: what
/// stands between its strings is ASCII that no mark composes with, so that each string
/// is normalized as it would be alone.
pub(super) fn to_json(value: &impl Serialize, what: &str) -> Result<Vec<u8>, AppError> {
    serde_json::to_string(value)
        .map(nfc)
        .map_err(|e| AppError::internal(format_args!("{what} json failed: {e}")))
}

/// `value` as indented JSON, its strings in NFC ([`to_json`]).
pub(super) fn to_pretty_json(value: &impl Serialize, what: &str) -> Result<Vec<u8>, AppError> {
    serde_json::to_string_pretty(value)
        .map(nfc)
        .map_err(|e| AppError::internal(format_args!("{what} json failed: {e}")))
}

/// The bytes of `text` in NFC.
fn nfc(text: String) -> Vec<u8> {
    match is_nfc_quick(text.chars()) {
        IsNormalized::Yes => text.into_bytes(),
        IsNormalized::No | IsNormalized::Maybe => text.nfc().collect::<String>().into_bytes(),
    }
}

/// Writes `item` as the next item of an open JSON array of which `written` were
/// written before it, and counts it.
pub(super) async fn write_item(
    writer: &mut ArchiveWriter,
    written: &mut u64,
    item: &impl Serialize,
    what: &str,
) -> Result<(), AppError> {
    if *written > 0 {
        writer.write(b",\n").await?;
    }
    writer.write(&to_json(item, what)?).await?;
    *written += 1;
    Ok(())
}

/// A JSON array in an entry of its own, written an item at a time.
pub(super) struct ArrayEntry {
    path: String,
    written: u64,
    begun: bool,
}

impl ArrayEntry {
    /// The array of the entry `path`, begun at its first item.
    pub(super) fn new(path: String) -> Self {
        Self {
            path,
            written: 0,
            begun: false,
        }
    }

    /// Begins the entry, if it was not.
    pub(super) async fn begin(&mut self, writer: &mut ArchiveWriter) -> Result<(), AppError> {
        if !self.begun {
            writer.start_entry(&self.path).await?;
            writer.write(b"[").await?;
            self.begun = true;
        }
        Ok(())
    }

    /// Writes `item` as the next item, beginning the entry before the first.
    pub(super) async fn push(
        &mut self,
        writer: &mut ArchiveWriter,
        item: &impl Serialize,
        what: &str,
    ) -> Result<(), AppError> {
        self.begin(writer).await?;
        write_item(writer, &mut self.written, item, what).await
    }

    /// Ends the array, if it was begun; how many items it holds.
    pub(super) async fn close(self, writer: &mut ArchiveWriter) -> Result<u64, AppError> {
        if self.begun {
            writer.write(b"]\n").await?;
        }
        Ok(self.written)
    }
}

/// Writes the entry `entry_path` as one JSON array of the rows `fetch_page` reads a page
/// of `page_size` at a time, each after the cursor `cursor_of` gives of the last row of
/// the page before; returns how many rows it wrote.
pub(super) async fn write_json_array_entry<T, F, Fut>(
    writer: &mut ArchiveWriter,
    (entry_path, page_size): (&str, i64),
    mut fetch_page: F,
    mut cursor_of: impl FnMut(&T) -> String,
) -> Result<u64, AppError>
where
    T: Serialize,
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Vec<T>, AppError>>,
{
    let mut entry = ArrayEntry::new(entry_path.to_owned());
    entry.begin(writer).await?;
    let mut cursor: Option<String> = None;
    loop {
        let page = fetch_page(cursor.clone()).await?;
        if page.is_empty() {
            break;
        }
        let next = page.last().map(&mut cursor_of);
        let done = i64::try_from(page.len()).is_ok_and(|len| len < page_size);
        for item in &page {
            entry.push(writer, item, "export").await?;
        }
        if done {
            break;
        }
        cursor = next;
    }
    entry.close(writer).await
}

/// Chunk size when streaming a spooled JSON array into an [`ArchiveWriter`].
const SPOOL_READ_CHUNK: usize = 64 * 1024;

/// Maps a spool file I/O error into an internal [`AppError`].
fn spool_io(what: &str, error: &std::io::Error) -> AppError {
    AppError::internal(format_args!("cannot {what} export spool: {error}"))
}

/// A JSON array spooled lazily to a [`Doomed`] temporary file so a single paginated scan
/// can stream live rows straight into the archive while keeping trashed rows bounded off
/// the heap until the live entry closes.
struct SpillArray {
    dir: PathBuf,
    path: String,
    spool: Option<(Doomed, BufWriter<tokio::fs::File>)>,
    written: u64,
    bytes: u64,
}

impl SpillArray {
    fn new(dir: PathBuf, path: String) -> Self {
        Self {
            dir,
            path,
            spool: None,
            written: 0,
            bytes: 0,
        }
    }

    async fn push(
        &mut self,
        writer: &ArchiveWriter,
        item: &impl Serialize,
        what: &str,
    ) -> Result<(), AppError> {
        let encoded = to_json(item, what)?;
        let prefix: &[u8] = if self.written == 0 { b"[" } else { b",\n" };
        let added = u64::try_from(prefix.len().saturating_add(encoded.len())).unwrap_or(u64::MAX);
        let projected = self.bytes.saturating_add(added);
        // Reserve 2 bytes for the closing `]\n` so the archive budget is honored up front.
        writer.check_budget(projected.saturating_add(2))?;
        if self.spool.is_none() {
            // Create the spool file and attach its `Doomed` cleanup guard inside the
            // blocking task so dropping the future mid-await still cleans up the file.
            let dir = self.dir.clone();
            let file_path = dir.join(format!("{}.spool", new_secret()));
            let (doomed, file) = tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&dir).map_err(|error| spool_io("prepare", &error))?;
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&file_path)
                    .map_err(|error| spool_io("create", &error))?;
                Ok::<_, AppError>((Doomed::file(file_path), tokio::fs::File::from_std(file)))
            })
            .await
            .map_err(|error| {
                AppError::internal(format_args!("export spool task failed: {error}"))
            })??;
            self.spool = Some((doomed, BufWriter::new(file)));
        }
        let Some((_, buf)) = &mut self.spool else {
            return Err(AppError::internal("export spool missing after creation"));
        };
        buf.write_all(prefix)
            .await
            .map_err(|error| spool_io("write", &error))?;
        buf.write_all(&encoded)
            .await
            .map_err(|error| spool_io("write", &error))?;
        self.bytes = projected;
        self.written += 1;
        Ok(())
    }

    async fn write_to(self, writer: &mut ArchiveWriter) -> Result<u64, AppError> {
        let Some((doomed, mut buf)) = self.spool else {
            return Ok(0);
        };
        buf.write_all(b"]\n")
            .await
            .map_err(|error| spool_io("close", &error))?;
        buf.flush()
            .await
            .map_err(|error| spool_io("flush", &error))?;
        let mut file = buf.into_inner();
        file.seek(SeekFrom::Start(0))
            .await
            .map_err(|error| spool_io("rewind", &error))?;
        writer.start_entry(&self.path).await?;
        let mut chunk = vec![0_u8; SPOOL_READ_CHUNK];
        loop {
            let read = file
                .read(&mut chunk)
                .await
                .map_err(|error| spool_io("read", &error))?;
            if read == 0 {
                break;
            }
            writer.write(&chunk[..read]).await?;
        }
        drop(file);
        doomed.remove().await;
        Ok(self.written)
    }
}

/// Writes two JSON array entries in one keyset-paginated pass: non-trashed rows stream
/// directly into `live_path` (begun immediately), while trashed rows (`is_trash`) spool
/// lazily to a temporary file in `spool_dir` and stream into `trash_path` once
/// `live_path` closes (omitted if none). Returns `(live_count, trash_count)`.
pub(super) async fn write_split_json_array_entries<T, F, Fut>(
    writer: &mut ArchiveWriter,
    (live_path, trash_path, spool_dir, page_size): (&str, &str, PathBuf, i64),
    mut fetch_page: F,
    mut is_trash: impl FnMut(&T) -> bool,
    mut cursor_of: impl FnMut(&T) -> String,
) -> Result<(u64, u64), AppError>
where
    T: Serialize,
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Vec<T>, AppError>>,
{
    let mut live = ArrayEntry::new(live_path.to_owned());
    live.begin(writer).await?;
    let mut trash = SpillArray::new(spool_dir, trash_path.to_owned());
    let mut cursor: Option<String> = None;
    loop {
        let page = fetch_page(cursor.clone()).await?;
        if page.is_empty() {
            break;
        }
        let next = page.last().map(&mut cursor_of);
        let done = i64::try_from(page.len()).is_ok_and(|len| len < page_size);
        for item in &page {
            if is_trash(item) {
                trash.push(writer, item, "export").await?;
            } else {
                live.push(writer, item, "export").await?;
            }
        }
        if done {
            break;
        }
        cursor = next;
    }
    let live_count = live.close(writer).await?;
    let trash_count = trash.write_to(writer).await?;
    Ok((live_count, trash_count))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{to_json, to_pretty_json};

    /// The text of `course.json`, `trip.json` and the manifest is composed (NFC) as the
    /// manifest says, whatever was stored: an accent typed apart and a syllable typed
    /// as its letters are written as one character each.
    #[test]
    fn what_is_written_is_composed() {
        let decomposed = json!({"title": ["Cafe\u{301}", "\u{1100}\u{1161}"]});
        let written = to_json(&decomposed, "test").expect("written");
        assert_eq!(
            written,
            "{\"title\":[\"Caf\u{e9}\",\"\u{ac00}\"]}".as_bytes()
        );
        let pretty = to_pretty_json(&decomposed, "test").expect("written");
        let pretty = String::from_utf8(pretty).expect("UTF-8");
        assert!(
            pretty.contains("Caf\u{e9}")
                && pretty.contains('\u{ac00}')
                && !pretty.contains('\u{301}'),
            "{pretty}"
        );
    }

    #[tokio::test]
    async fn spill_array_drop_cleans_up_spool_file() {
        let dir = std::env::temp_dir().join(format!("fvoci-spill-test-{}", fvoci_model::new_id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let writer = super::ArchiveWriter::new();
        let spool_count = || {
            std::fs::read_dir(&dir)
                .expect("read dir")
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|ext| ext == "spool"))
                .count()
        };
        {
            let mut spill = super::SpillArray::new(dir.clone(), "trash.json".to_owned());
            spill
                .push(&writer, &json!({"id": "c1"}), "test")
                .await
                .expect("push to spool");
            assert_eq!(spool_count(), 1, "spool file created on first push");
        }
        for _ in 0..100 {
            if spool_count() == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(spool_count(), 0, "dropping SpillArray cleans up spool file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
