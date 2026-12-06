//! Constant-memory streaming document capture that spills ZIP/OLE2 candidate uploads to
//! a bounded temporary file under `tmp_path` instead of buffering up to 32 MiB in RAM.

use std::io;
use std::path::{Path, PathBuf};

use fvoci_model::new_id;
use tokio::fs::{self, File};
use tokio::io::{AsyncWriteExt as _, BufWriter};

use super::{MAGIC_PREFIX_LEN, MAX_EXTRACT_INPUT_BYTES, may_have_extractable_text};

/// Small fixed I/O buffer for the disk spill writer (8 KiB).
const SPILL_BUF_BYTES: usize = 8 * 1024;

/// A temporary spilled candidate file under `tmp_path`, unlinked automatically on drop.
pub(crate) struct TempSpillFile {
    path: PathBuf,
    len: usize,
}

impl TempSpillFile {
    /// Path to the spilled temporary file on disk.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Exact byte length written to the spill file.
    pub(crate) const fn len(&self) -> usize {
        self.len
    }
}

impl std::fmt::Debug for TempSpillFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TempSpillFile")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

impl Drop for TempSpillFile {
    fn drop(&mut self) {
        remove_on_drop(std::mem::take(&mut self.path));
    }
}

/// Outcome of streaming upload magic-header sniffing and disk-spilled capture.
#[derive(Debug)]
pub(crate) enum CapturedUpload {
    /// Candidate ZIP/OLE2 payload spilled to a bounded temporary file (`<= 32 MiB`).
    Spilled(TempSpillFile),
    /// Candidate document header matched but exceeded [`MAX_EXTRACT_INPUT_BYTES`].
    TooLarge,
    /// Stream did not match a ZIP or OLE2 document header (or spilling failed cleanly).
    NotCandidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureState {
    Peeking,
    Spilling,
    NotCandidate,
    TooLarge,
}

/// Constant-memory async byte observer that sniffs the leading magic header and spills
/// candidate ZIP/OLE2 payloads (`<= MAX_EXTRACT_INPUT_BYTES`) to a temp file under
/// `tmp_dir` without blocking Tokio worker threads.
///
/// Holds at most 8 KiB in memory regardless of upload size. Any spill file is deleted
/// immediately if the stream exceeds [`MAX_EXTRACT_INPUT_BYTES`] or if dropped early.
pub(crate) struct CaptureSpill {
    tmp_dir: PathBuf,
    head: [u8; MAGIC_PREFIX_LEN],
    head_len: usize,
    state: CaptureState,
    writer: Option<BufWriter<File>>,
    spill_path: Option<PathBuf>,
    written: usize,
}

impl CaptureSpill {
    /// Creates a new capture observer targeting `tmp_dir`.
    pub(crate) fn new(tmp_dir: PathBuf) -> Self {
        Self {
            tmp_dir,
            head: [0; MAGIC_PREFIX_LEN],
            head_len: 0,
            state: CaptureState::Peeking,
            writer: None,
            spill_path: None,
            written: 0,
        }
    }

    /// Creates a capture observer that immediately marks a known oversized candidate as
    /// `TooLarge` without opening a spill file once the magic header is seen.
    pub(crate) fn with_declared_len(tmp_dir: PathBuf, declared_len: Option<u64>) -> Self {
        let over_limit = declared_len
            .is_some_and(|n| n > u64::try_from(MAX_EXTRACT_INPUT_BYTES).unwrap_or(u64::MAX));
        let mut spill = Self::new(tmp_dir);
        if over_limit {
            // Still sniff the first 8 bytes so non-document large files report NotCandidate
            // (not truncated), while oversized ZIP/OLE2 skip spilling immediately.
            spill.written = MAX_EXTRACT_INPUT_BYTES;
        }
        spill
    }

    /// Feeds the next streamed chunk into the sniffer / bounded async disk spill.
    pub(crate) async fn observe(&mut self, mut chunk: &[u8]) {
        if matches!(
            self.state,
            CaptureState::NotCandidate | CaptureState::TooLarge
        ) || chunk.is_empty()
        {
            return;
        }
        if self.state == CaptureState::Peeking {
            let need = MAGIC_PREFIX_LEN.saturating_sub(self.head_len);
            let take = need.min(chunk.len());
            self.head[self.head_len..self.head_len + take].copy_from_slice(&chunk[..take]);
            self.head_len += take;
            chunk = &chunk[take..];
            if self.head_len < MAGIC_PREFIX_LEN {
                return;
            }
            if !may_have_extractable_text(&self.head) {
                self.state = CaptureState::NotCandidate;
                return;
            }
            // Pre-flagged oversized declared length: no disk write needed.
            if self.written >= MAX_EXTRACT_INPUT_BYTES {
                self.state = CaptureState::TooLarge;
                return;
            }
            if !self.open_spill_and_write_head().await {
                return;
            }
        }
        if self.state == CaptureState::Spilling && !chunk.is_empty() {
            if self.written.saturating_add(chunk.len()) > MAX_EXTRACT_INPUT_BYTES {
                self.discard_spill_async().await;
                self.state = CaptureState::TooLarge;
                return;
            }
            if let Some(writer) = self.writer.as_mut() {
                if let Err(error) = writer.write_all(chunk).await {
                    tracing::warn!(%error, "text-capture spill write failed; skipping extraction");
                    self.discard_spill_async().await;
                    self.state = CaptureState::NotCandidate;
                } else {
                    self.written += chunk.len();
                }
            }
        }
    }

    /// Flushes and consumes the observer, returning the captured file (if any).
    pub(crate) async fn into_captured(mut self) -> CapturedUpload {
        match self.state {
            CaptureState::Spilling => self.finish_spilled().await,
            CaptureState::Peeking if may_have_extractable_text(&self.head[..self.head_len]) => {
                if self.open_spill_and_write_head().await {
                    self.finish_spilled().await
                } else {
                    CapturedUpload::NotCandidate
                }
            }
            CaptureState::TooLarge => CapturedUpload::TooLarge,
            _ => CapturedUpload::NotCandidate,
        }
    }

    async fn finish_spilled(&mut self) -> CapturedUpload {
        if let Some(mut writer) = self.writer.take()
            && let Err(error) = writer.flush().await
        {
            tracing::warn!(%error, "text-capture spill flush failed; skipping extraction");
            self.discard_spill_async().await;
            return CapturedUpload::NotCandidate;
        }
        match self.spill_path.take() {
            Some(path) if self.written > 0 => CapturedUpload::Spilled(TempSpillFile {
                path,
                len: self.written,
            }),
            Some(path) => {
                remove_quietly_async(&path).await;
                CapturedUpload::NotCandidate
            }
            None => CapturedUpload::NotCandidate,
        }
    }

    async fn open_spill_and_write_head(&mut self) -> bool {
        let head = self.head;
        let len = self.head_len;
        self.open_spill_and_write_slice(&head[..len]).await
    }

    async fn open_spill_and_write_slice(&mut self, initial: &[u8]) -> bool {
        if let Err(error) = fs::create_dir_all(&self.tmp_dir).await {
            tracing::warn!(%error, dir = %self.tmp_dir.display(), "cannot create text-capture tmp_dir");
            self.state = CaptureState::NotCandidate;
            return false;
        }
        let path = self.tmp_dir.join(format!("capture-{}", new_id()));
        let file = match File::create(&path).await {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "cannot create text-capture spill file");
                self.state = CaptureState::NotCandidate;
                return false;
            }
        };
        let mut writer = BufWriter::with_capacity(SPILL_BUF_BYTES, file);
        if let Err(error) = writer.write_all(initial).await {
            tracing::warn!(%error, path = %path.display(), "cannot write text-capture header");
            drop(writer);
            remove_quietly_async(&path).await;
            self.state = CaptureState::NotCandidate;
            return false;
        }
        self.spill_path = Some(path);
        self.writer = Some(writer);
        self.written = initial.len();
        self.state = CaptureState::Spilling;
        true
    }

    async fn discard_spill_async(&mut self) {
        self.writer = None;
        if let Some(path) = self.spill_path.take() {
            remove_quietly_async(&path).await;
        }
        self.written = 0;
    }
}

impl Drop for CaptureSpill {
    fn drop(&mut self) {
        self.writer = None;
        if let Some(path) = self.spill_path.take() {
            remove_on_drop(path);
        }
        self.written = 0;
    }
}

async fn remove_quietly_async(path: &Path) {
    if let Err(error) = fs::remove_file(path).await
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "could not delete text-capture spill file");
    }
}

fn remove_on_drop(path: PathBuf) {
    if path.as_os_str().is_empty() {
        return;
    }
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            remove_quietly_async(&path).await;
        });
    } else if let Err(error) = std::fs::remove_file(&path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "could not delete text-capture spill file");
    }
}
