//! Bounded streaming decompression channels for [`SafeBundle`], and the parse-timeout
//! guards of scanning and parsing.

use std::io;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::bundle::{BundleBudget, BundleEntry, SafeBundle, stream_decompress};
use crate::error::AppError;

#[cfg(test)]
#[path = "notion_bundle_tests.rs"]
mod notion_bundle_tests;

/// Depth of the backpressured chunk channel feeding [`StreamingBlobSink`](crate::app::blob_sink::StreamingBlobSink).
const STREAM_CHANNEL_CAPACITY: usize = 2;

/// Returns a client-facing error when scanning or parsing a bundle exceeds its deadline.
pub(crate) fn parse_timeout_error(timeout: Duration) -> AppError {
    AppError::bad_request(format_args!(
        "archive import exceeded maximum parse timeout of {}s",
        timeout.as_secs().max(1)
    ))
}

/// Verifies `Instant::now()` has not reached `deadline`, returning [`parse_timeout_error`] if it has.
pub(crate) fn check_parse_deadline(deadline: Instant, timeout: Duration) -> Result<(), AppError> {
    if Instant::now() >= deadline {
        return Err(parse_timeout_error(timeout));
    }
    Ok(())
}

/// Remaining duration until `deadline`, or [`parse_timeout_error`] if already expired.
pub(crate) fn remaining_timeout(
    deadline: Instant,
    timeout: Duration,
) -> Result<Duration, AppError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| parse_timeout_error(timeout))
}

/// Runs `work` off the runtime within what is left of an import's parse `deadline`, whose
/// whole is `timeout`. Past the deadline the import is refused, once `work` has ended:
/// whoever holds the import's slot holds it until this returns, so no work of an import
/// goes on after its slot is given back. `work` is bounded itself.
///
/// # Errors
///
/// 400 past the deadline ([`parse_timeout_error`]); 500 where `work` panicked, named by
/// `task`.
pub(crate) async fn blocking_before<T: Send + 'static>(
    deadline: Instant,
    timeout: Duration,
    task: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    let remain = remaining_timeout(deadline, timeout)?;
    let mut running = tokio::task::spawn_blocking(work);
    let Ok(ended) = tokio::time::timeout(remain, &mut running).await else {
        if let Err(error) = running.await {
            tracing::warn!(%error, task, "the work of an import past its deadline failed");
        }
        return Err(parse_timeout_error(timeout));
    };
    ended.map_err(|error| AppError::internal(format_args!("{task} task failed: {error}")))
}

/// [`io::Write`] adapter that forwards decompressed chunks over a bounded Tokio channel.
struct ChannelWriter {
    tx: mpsc::Sender<Vec<u8>>,
}

impl io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .blocking_send(buf.to_vec())
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "stream consumer dropped"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The decompressed chunks of one entry, read off the async runtime
/// ([`SafeBundle::stream_entry`]). The channel closing says only that the decompressor
/// stopped: [`Self::finish`] says whether it reached the end.
pub(crate) struct EntryStream {
    chunks: mpsc::Receiver<Vec<u8>>,
    task: JoinHandle<Result<u64, AppError>>,
}

impl EntryStream {
    /// Runs `produce` off the async runtime, its writes the chunks of the stream; what it
    /// returns is what [`Self::finish`] says.
    pub(crate) fn spawn(
        produce: impl FnOnce(&mut dyn io::Write) -> Result<u64, AppError> + Send + 'static,
    ) -> Self {
        let (tx, chunks) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        let task = tokio::task::spawn_blocking(move || produce(&mut ChannelWriter { tx }));
        Self { chunks, task }
    }

    /// The next chunk, or `None` once the decompressor stopped, at the end or not.
    pub(crate) async fn next(&mut self) -> Option<Vec<u8>> {
        self.chunks.recv().await
    }

    /// Waits for the decompressor and says how it stopped: the entry's bytes all read,
    /// or the limit, ratio or archive error that stopped it, or a panic (500). An entry
    /// cut short is never taken for a whole one.
    ///
    /// # Errors
    ///
    /// The decompressor's error, or an internal error if it panicked.
    pub(crate) async fn finish(self) -> Result<u64, AppError> {
        drop(self.chunks);
        self.task.await.map_err(|error| {
            AppError::internal(format_args!("archive entry decompression failed: {error}"))
        })?
    }
}

impl SafeBundle {
    /// Streams a validated entry off the async runtime as bounded decompressed chunks,
    /// enforcing `limit` and compression ratios without buffering or copying the entry to
    /// disk. No parse deadline: the reader's pace is the storage's, and the byte, ratio
    /// and count limits already bound the work.
    pub(crate) fn stream_entry(&self, entry: &BundleEntry, limit: u64) -> EntryStream {
        let mut opened = self.opened_archive(entry);
        let entry_index = entry.entry_index();
        let limits = self.limits();
        EntryStream::spawn(move |mut writer| {
            let mut budget = BundleBudget::default();
            stream_decompress(
                &mut opened,
                entry_index,
                limit,
                &limits,
                None,
                &mut budget,
                &mut writer,
            )
        })
    }
}
