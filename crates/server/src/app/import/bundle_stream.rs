//! Bounded streaming decompression channels and parse-timeout guards for [`SafeBundle`].

use std::io;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::bundle::{BundleBudget, BundleEntry, SafeBundle, stream_decompress};
use crate::error::AppError;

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

/// [`io::Write`] adapter that forwards decompressed chunks over a bounded Tokio channel.
struct ChannelWriter {
    tx: mpsc::Sender<Result<Vec<u8>, AppError>>,
}

impl io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .blocking_send(Ok(buf.to_vec()))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "stream consumer dropped"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SafeBundle {
    /// Streams a validated entry off the async runtime as bounded decompressed chunks,
    /// enforcing `limit`, compression ratios, and `deadline` without buffering or copying
    /// the entry to disk.
    pub(crate) fn stream_entry_chunks(
        &self,
        entry: &BundleEntry,
        limit: u64,
        deadline: Instant,
    ) -> mpsc::Receiver<Result<Vec<u8>, AppError>> {
        let mut opened = self.opened_archive(entry);
        let entry_index = entry.entry_index();
        let limits = self.limits();
        let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        tokio::task::spawn_blocking(move || {
            let mut budget = BundleBudget::default();
            let mut writer = ChannelWriter { tx: tx.clone() };
            if let Err(error) = stream_decompress(
                &mut opened,
                entry_index,
                limit,
                &limits,
                deadline,
                &mut budget,
                &mut writer,
            ) {
                let _ = tx.blocking_send(Err(error));
            }
        });
        rx
    }
}
