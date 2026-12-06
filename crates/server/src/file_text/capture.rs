//! Constant-memory streaming document capture that spills ZIP/OLE2 candidate uploads to
//! a bounded temporary file under `tmp_path` instead of buffering up to 32 MiB in RAM.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use fvoci_model::new_id;
use tokio::io::{AsyncRead, ReadBuf};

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
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %self.path.display(), "could not remove text-capture spill file");
        }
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

/// Constant-memory byte observer that sniffs the leading magic header and spills candidate
/// ZIP/OLE2 payloads (`<= MAX_EXTRACT_INPUT_BYTES`) to a temp file under `tmp_dir`.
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
    ///
    /// When `declared_len` already exceeds [`MAX_EXTRACT_INPUT_BYTES`], no spill file is
    /// ever opened; only the leading magic bytes are sniffed to distinguish `TooLarge`
    /// from `NotCandidate`.
    pub(crate) fn new(tmp_dir: PathBuf, declared_len: Option<u64>) -> Self {
        let _ = declared_len;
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
        let mut spill = Self::new(tmp_dir, declared_len);
        if over_limit {
            // Still sniff the first 8 bytes so non-document large files report NotCandidate
            // (not truncated), while oversized ZIP/OLE2 skip spilling immediately.
            spill.written = MAX_EXTRACT_INPUT_BYTES;
        }
        spill
    }

    /// Feeds the next streamed chunk into the sniffer / bounded disk spill.
    pub(crate) fn observe(&mut self, mut chunk: &[u8]) {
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
            if !self.open_spill_and_write_head() {
                return;
            }
        }
        if self.state == CaptureState::Spilling && !chunk.is_empty() {
            if self.written.saturating_add(chunk.len()) > MAX_EXTRACT_INPUT_BYTES {
                self.discard_spill();
                self.state = CaptureState::TooLarge;
                return;
            }
            if let Some(writer) = self.writer.as_mut() {
                if let Err(error) = writer.write_all(chunk) {
                    tracing::warn!(%error, "text-capture spill write failed; skipping extraction");
                    self.discard_spill();
                    self.state = CaptureState::NotCandidate;
                } else {
                    self.written += chunk.len();
                }
            }
        }
    }

    /// Flushes and consumes the observer, returning the captured file (if any).
    pub(crate) fn into_captured(mut self) -> CapturedUpload {
        match self.state {
            CaptureState::Spilling => {
                if let Some(mut writer) = self.writer.take()
                    && let Err(error) = writer.flush()
                {
                    tracing::warn!(%error, "text-capture spill flush failed; skipping extraction");
                    self.discard_spill();
                    return CapturedUpload::NotCandidate;
                }
                match self.spill_path.take() {
                    Some(path) if self.written > 0 => CapturedUpload::Spilled(TempSpillFile {
                        path,
                        len: self.written,
                    }),
                    Some(path) => {
                        remove_quietly(&path);
                        CapturedUpload::NotCandidate
                    }
                    None => CapturedUpload::NotCandidate,
                }
            }
            CaptureState::Peeking if may_have_extractable_text(&self.head[..self.head_len]) => {
                if self.open_spill_and_write_head() {
                    self.into_captured()
                } else {
                    CapturedUpload::NotCandidate
                }
            }
            CaptureState::TooLarge => CapturedUpload::TooLarge,
            _ => CapturedUpload::NotCandidate,
        }
    }

    fn open_spill_and_write_head(&mut self) -> bool {
        let head = self.head;
        self.open_spill_and_write_slice(&head[..self.head_len])
    }

    fn open_spill_and_write_slice(&mut self, initial: &[u8]) -> bool {
        if let Err(error) = fs::create_dir_all(&self.tmp_dir) {
            tracing::warn!(%error, dir = %self.tmp_dir.display(), "cannot create text-capture tmp_dir");
            self.state = CaptureState::NotCandidate;
            return false;
        }
        let path = self.tmp_dir.join(format!("capture-{}", new_id()));
        let file = match File::create(&path) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "cannot create text-capture spill file");
                self.state = CaptureState::NotCandidate;
                return false;
            }
        };
        let mut writer = BufWriter::with_capacity(SPILL_BUF_BYTES, file);
        if let Err(error) = writer.write_all(initial) {
            tracing::warn!(%error, path = %path.display(), "cannot write text-capture header");
            drop(writer);
            remove_quietly(&path);
            self.state = CaptureState::NotCandidate;
            return false;
        }
        self.spill_path = Some(path);
        self.writer = Some(writer);
        self.written = initial.len();
        self.state = CaptureState::Spilling;
        true
    }

    fn discard_spill(&mut self) {
        self.writer = None;
        if let Some(path) = self.spill_path.take() {
            remove_quietly(&path);
        }
        self.written = 0;
    }
}

impl Drop for CaptureSpill {
    fn drop(&mut self) {
        self.discard_spill();
    }
}

fn remove_quietly(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "could not delete text-capture spill file");
    }
}

/// [`AsyncRead`] tee wrapper backed by [`CaptureSpill`] for streaming readers.
pub(crate) struct CaptureReader<'a> {
    inner: &'a mut (dyn AsyncRead + Send + Unpin),
    spill: CaptureSpill,
}

impl<'a> CaptureReader<'a> {
    /// Wraps `inner` without allocating until a candidate document header is observed.
    pub(crate) fn new(inner: &'a mut (dyn AsyncRead + Send + Unpin), tmp_dir: PathBuf) -> Self {
        Self {
            inner,
            spill: CaptureSpill::new(tmp_dir, None),
        }
    }

    /// Consumes the reader and returns the captured spill outcome.
    pub(crate) fn into_captured(self) -> CapturedUpload {
        self.spill.into_captured()
    }
}

impl AsyncRead for CaptureReader<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut *self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &poll {
            let filled = buf.filled();
            if filled.len() > before {
                self.spill.observe(&filled[before..]);
            }
        }
        poll
    }
}
