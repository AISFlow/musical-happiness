//! Cloudflare R2 strict equal non-trailing multipart part-length guard.
//!
//! Unlike AWS S3 and `MinIO`, Cloudflare R2 rejects `CompleteMultipartUpload` with
//! `400 InvalidPart` unless **every non-trailing part (`0 .. N-2`)** is at least 5 MiB
//! and has the exact same byte length. Tracking part sizes here catches any violation
//! before sending `CompleteMultipartUpload` (and mirrors the server-side check in
//! `FakeS3` so tests cannot drift).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use bytes::Bytes;

use crate::storage::StorageError;

/// Formats a duration in milliseconds for `object_store` client config keys.
pub(super) fn millis(duration: std::time::Duration) -> String {
    format!("{}ms", duration.as_millis())
}

/// Maps `object_store::Error` into [`StorageError`], keeping missing keys as `NotFound`.
pub(super) fn convert(error: object_store::Error, path: &str) -> StorageError {
    match error {
        object_store::Error::NotFound { .. } => StorageError::NotFound(path.to_owned()),
        other => StorageError::ObjectStore(other),
    }
}

/// Sums byte lengths across chunk buffers without overflowing.
pub(super) fn sum_chunk_bytes(chunks: &[Bytes]) -> u64 {
    chunks
        .iter()
        .map(|chunk| u64::try_from(chunk.len()).unwrap_or(u64::MAX))
        .sum()
}

/// Minimum byte length of every non-trailing S3 / Cloudflare R2 multipart part (5 MiB).
pub(crate) const R2_MIN_PART_BYTES: u64 = 5 * 1024 * 1024;

/// Maximum aborted multipart IDs remembered as tombstones so a late in-flight `put_part`
/// cannot re-create a leaked tracker entry after `abort_multipart`.
const MAX_ABORTED_TOMBSTONES: usize = 4096;

/// Validates Cloudflare R2's equal non-trailing part-length invariant over ordered part
/// sizes `part_sizes` (for parts `1..=N`).
///
/// # Errors
///
/// Returns [`StorageError::InvalidPart`] (`400 InvalidPart`) if `part_sizes.len() >= 2`
/// and any non-trailing part (`0 .. N-2`) is `< 5 MiB` or differs in length from part 1.
pub fn validate_r2_part_sizes(part_sizes: &[u64]) -> Result<(), StorageError> {
    if part_sizes.len() < 2 {
        return Ok(());
    }
    let non_trailing = &part_sizes[..part_sizes.len() - 1];
    let expected = non_trailing[0];
    if expected < R2_MIN_PART_BYTES {
        return Err(StorageError::InvalidPart(format!(
            "400 InvalidPart: non-trailing part 1 length {expected} is below R2 minimum \
             {R2_MIN_PART_BYTES} bytes"
        )));
    }
    for (idx, &size) in non_trailing.iter().enumerate() {
        if size < R2_MIN_PART_BYTES || size != expected {
            return Err(StorageError::InvalidPart(format!(
                "400 InvalidPart: non-trailing part {} length {size} differs from part 1 length \
                 {expected} (Cloudflare R2 requires identical non-trailing part sizes >= 5 MiB)",
                idx + 1
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
struct TrackerState {
    uploads: HashMap<String, BTreeMap<usize, u64>>,
    aborted: HashSet<String>,
    aborted_order: VecDeque<String>,
}

/// Per-upload tracker of uploaded part byte lengths for [`super::S3Files`].
#[derive(Debug, Default, Clone)]
pub(super) struct PartLengthTracker {
    state: Arc<Mutex<TrackerState>>,
}

impl PartLengthTracker {
    /// Clears any stale tombstone for a freshly created `upload_id`.
    pub(super) fn clear_aborted(&self, upload_id: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.aborted.remove(upload_id);
    }

    /// Records `byte_len` for 0-based `index` of `upload_id` unless it was already aborted.
    pub(super) fn record(&self, upload_id: &str, index: usize, byte_len: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.aborted.contains(upload_id) {
            return;
        }
        state
            .uploads
            .entry(upload_id.to_owned())
            .or_default()
            .insert(index, byte_len);
    }

    /// Validates all tracked non-trailing part lengths for `upload_id` (falling back to
    /// `explicit_sizes` for parts uploaded before a process restart) and removes the entry.
    pub(super) fn validate_and_take(
        &self,
        upload_id: &str,
        part_count: usize,
        explicit_sizes: Option<&[u64]>,
    ) -> Result<(), StorageError> {
        let tracked = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.aborted.remove(upload_id);
            state.uploads.remove(upload_id)
        };
        if let Some(sizes) = explicit_sizes {
            validate_r2_part_sizes(sizes)?;
        }
        if let Some(tracked) = tracked {
            let mut ordered = Vec::with_capacity(part_count);
            for idx in 0..part_count {
                if let Some(&len) = tracked.get(&idx) {
                    ordered.push(len);
                } else if let Some(&len) = explicit_sizes.and_then(|s| s.get(idx)) {
                    ordered.push(len);
                } else {
                    return Ok(());
                }
            }
            validate_r2_part_sizes(&ordered)?;
        }
        Ok(())
    }

    /// Drops tracked state for an aborted upload and records a bounded tombstone so a late
    /// in-flight `put_part` completion cannot re-create a leaked entry.
    pub(super) fn mark_aborted(&self, upload_id: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.uploads.remove(upload_id);
        if state.aborted.insert(upload_id.to_owned()) {
            state.aborted_order.push_back(upload_id.to_owned());
            while state.aborted_order.len() > MAX_ABORTED_TOMBSTONES {
                if let Some(oldest) = state.aborted_order.pop_front() {
                    state.aborted.remove(&oldest);
                }
            }
        }
    }
}

/// Tracks storage paths currently being written by [`super::S3Files::write`] (`BufWriter`)
/// so the orphan-multipart sweep never aborts a healthy in-flight write.
#[derive(Debug, Default, Clone)]
pub(super) struct ActiveWritePaths {
    counts: Arc<Mutex<HashMap<String, usize>>>,
}

impl ActiveWritePaths {
    pub(super) fn register(&self, path: String) -> ActiveWriteGuard {
        let mut map = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *map.entry(path.clone()).or_insert(0) += 1;
        ActiveWriteGuard {
            counts: Arc::clone(&self.counts),
            path,
        }
    }

    pub(super) fn is_active(&self, path: &str) -> bool {
        self.counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(path)
    }
}

/// RAII guard unregistering an active `S3Files::write` path once completed or aborted.
pub(super) struct ActiveWriteGuard {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    path: String,
}

impl Drop for ActiveWriteGuard {
    fn drop(&mut self) {
        let mut map = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = map.get_mut(&self.path) {
            if *count <= 1 {
                map.remove(&self.path);
            } else {
                *count -= 1;
            }
        }
    }
}

/// Aborts an incomplete `object_store::buffered::BufWriter` multipart upload in the
/// background if the write future is cancelled or timed out mid-stream.
pub(super) struct UnfinishedMultipartWrite {
    pub(super) writer: Option<object_store::buffered::BufWriter>,
    pub(super) path: String,
    active: Option<ActiveWriteGuard>,
}

impl UnfinishedMultipartWrite {
    pub(super) fn new(
        writer: object_store::buffered::BufWriter,
        path: String,
        active_writes: &ActiveWritePaths,
    ) -> Self {
        let active = active_writes.register(path.clone());
        Self {
            writer: Some(writer),
            path,
            active: Some(active),
        }
    }
}

impl Drop for UnfinishedMultipartWrite {
    fn drop(&mut self) {
        let Some(mut writer) = self.writer.take() else {
            return;
        };
        let path = std::mem::take(&mut self.path);
        let active = self.active.take();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _active = active;
                if let Err(abort) = writer.abort().await {
                    tracing::warn!(error = %abort, path, "cannot abort cancelled multipart upload");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::BLOB_PART_BYTES;

    use super::*;

    #[test]
    fn equal_10mib_non_trailing_with_smaller_tail_passes() {
        let p = u64::try_from(BLOB_PART_BYTES).expect("fits");
        validate_r2_part_sizes(&[p, p, 7 * 1024 * 1024]).expect("valid R2 parts");
        validate_r2_part_sizes(&[p, 1]).expect("valid 10MiB + 1B");
        validate_r2_part_sizes(&[1024]).expect("single part may be < 5MiB");
    }

    #[test]
    fn unequal_non_trailing_parts_fail_with_invalid_part() {
        let err = validate_r2_part_sizes(&[7 * 1024 * 1024, 6 * 1024 * 1024, 1024])
            .expect_err("unequal non-trailing parts must fail");
        assert!(matches!(err, StorageError::InvalidPart(_)), "{err:?}");
        assert!(err.to_string().contains("400 InvalidPart"), "{err}");
    }

    #[test]
    fn non_trailing_part_under_5mib_fails() {
        let err = validate_r2_part_sizes(&[4 * 1024 * 1024, 4 * 1024 * 1024, 1024])
            .expect_err("non-trailing part under 5 MiB must fail");
        assert!(matches!(err, StorageError::InvalidPart(_)), "{err:?}");
    }

    #[test]
    fn late_record_after_abort_does_not_leak_tracker_entry() {
        let tracker = PartLengthTracker::default();
        tracker.record("up-1", 0, 10 * 1024 * 1024);
        tracker.mark_aborted("up-1");
        tracker.record("up-1", 1, 10 * 1024 * 1024);
        let state = tracker.state.lock().expect("lock");
        assert!(
            !state.uploads.contains_key("up-1"),
            "aborted upload must not be re-created by a late put_part record"
        );
    }
}
