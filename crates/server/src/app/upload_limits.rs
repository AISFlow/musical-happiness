//! Bounded concurrency controls for streaming uploads and in-flight S3 multipart parts.
//!
//! Enforces three independent memory ceilings:
//! 1. `max_concurrent_large_uploads` — server-wide cap on concurrent large (`> 10 MiB`)
//!    uploads; excess returns HTTP `429` with `Retry-After`.
//! 2. `max_concurrent_large_uploads_per_org` — per-organization cap on concurrent large
//!    uploads; excess returns HTTP `429` with `Retry-After`.
//! 3. `max_in_flight_s3_parts` — server-wide semaphore limiting concurrent S3 `UploadPart`
//!    payloads held in memory.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::UploadSettings;
use crate::error::AppError;

/// Default `Retry-After` hint (in seconds) returned on 429 when large-upload slots are full.
pub(crate) const UPLOAD_BUSY_RETRY_AFTER_SECONDS: u64 = 5;

/// Shared concurrency limiter held on `AppInner`.
#[derive(Debug)]
pub(crate) struct UploadConcurrency {
    server_large: Arc<Semaphore>,
    per_org_cap: usize,
    org_large: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    s3_parts: Arc<Semaphore>,
    active_sink_multiparts: Arc<Mutex<HashSet<String>>>,
}

impl UploadConcurrency {
    /// Creates a new limiter from validated [`UploadSettings`].
    pub(crate) fn new(settings: UploadSettings) -> Self {
        let server_cap = usize::try_from(settings.max_concurrent_large_uploads)
            .unwrap_or(8)
            .max(1);
        let org_cap = usize::try_from(settings.max_concurrent_large_uploads_per_org)
            .unwrap_or(4)
            .max(1);
        let part_cap = usize::try_from(settings.max_in_flight_s3_parts)
            .unwrap_or(4)
            .max(1);
        Self {
            server_large: Arc::new(Semaphore::new(server_cap)),
            per_org_cap: org_cap,
            org_large: Arc::new(Mutex::new(HashMap::new())),
            s3_parts: Arc::new(Semaphore::new(part_cap)),
            active_sink_multiparts: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Registers an in-flight single-request S3 multipart ID so the orphan sweep skips it.
    pub(crate) fn register_sink_multipart(&self, upload_id: &str) {
        self.active_sink_multiparts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(upload_id.to_owned());
    }

    /// Unregisters a completed or aborted in-flight single-request S3 multipart ID.
    pub(crate) fn unregister_sink_multipart(&self, upload_id: &str) {
        self.active_sink_multiparts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(upload_id);
    }

    /// Returns whether `upload_id` belongs to a live in-process `StreamingBlobSink`.
    pub(crate) fn is_sink_multipart_active(&self, upload_id: &str) -> bool {
        self.active_sink_multiparts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(upload_id)
    }

    /// Tries to acquire both a server-wide and a per-organization large-upload slot without
    /// blocking. Returns `429 Too Many Requests` with `Retry-After` if either cap is full.
    pub(crate) fn try_acquire_large(
        &self,
        org_id: Option<&str>,
    ) -> Result<LargeUploadSlot, AppError> {
        let server_permit = Arc::clone(&self.server_large)
            .try_acquire_owned()
            .map_err(|_| AppError::uploads_busy(UPLOAD_BUSY_RETRY_AFTER_SECONDS))?;
        let org_permit = match org_id {
            Some(org) => {
                let sem = {
                    let mut map = self
                        .org_large
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    Arc::clone(
                        map.entry(org.to_owned())
                            .or_insert_with(|| Arc::new(Semaphore::new(self.per_org_cap))),
                    )
                };
                if let Ok(permit) = sem.try_acquire_owned() {
                    Some(OrgPermit {
                        map: Arc::clone(&self.org_large),
                        org_id: org.to_owned(),
                        permit: Some(permit),
                    })
                } else {
                    drop(server_permit);
                    // Clean up the map entry if nobody else holds it.
                    let mut map = self
                        .org_large
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if map.get(org).is_some_and(|s| Arc::strong_count(s) == 1) {
                        map.remove(org);
                    }
                    return Err(AppError::uploads_busy(UPLOAD_BUSY_RETRY_AFTER_SECONDS));
                }
            }
            None => None,
        };
        Ok(LargeUploadSlot {
            _server: server_permit,
            _org: org_permit,
        })
    }

    /// Acquires one in-flight S3 `UploadPart` permit, waiting asynchronously when at capacity.
    pub(crate) async fn acquire_s3_part(&self) -> Result<OwnedSemaphorePermit, AppError> {
        Arc::clone(&self.s3_parts)
            .acquire_owned()
            .await
            .map_err(|_| AppError::service_unavailable("s3 upload part limiter closed"))
    }
}

/// RAII guard holding both the server-wide and per-organization large-upload slots.
#[derive(Debug)]
#[must_use = "hold the large upload slot until the upload finishes or aborts"]
pub(crate) struct LargeUploadSlot {
    _server: OwnedSemaphorePermit,
    _org: Option<OrgPermit>,
}

#[derive(Debug)]
struct OrgPermit {
    map: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    org_id: String,
    permit: Option<OwnedSemaphorePermit>,
}

impl Drop for OrgPermit {
    fn drop(&mut self) {
        // The map stays locked from before the permit goes until its entry is looked
        // at: of two slots of an organization that end together, each counted the
        // other's semaphore otherwise, and both left the entry.
        let mut map = self
            .map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(self.permit.take());
        // Held by `map` alone: no slot is left, and no slot is being taken.
        let unused = |sem: &Arc<Semaphore>| Arc::strong_count(sem) == 1;
        if map.get(&self.org_id).is_some_and(unused) {
            map.remove(&self.org_id);
        }
    }
}

/// Serializes mid-stream `Sha256` state to bytes for persistence on locked TUS rows.
pub(crate) fn serialize_sha256(hasher: &sha2::Sha256) -> Vec<u8> {
    use sha2::digest::common::hazmat::SerializableState;
    SerializableState::serialize(hasher).as_slice().to_vec()
}

/// Restores a mid-stream `Sha256` hasher previously produced by [`serialize_sha256`].
pub(crate) fn deserialize_sha256(bytes: &[u8]) -> Result<sha2::Sha256, AppError> {
    use sha2::digest::common::hazmat::{SerializableState, SerializedState};
    let arr = SerializedState::<sha2::Sha256>::try_from(bytes)
        .map_err(|_| AppError::internal("corrupt persisted sha256 state length"))?;
    SerializableState::deserialize(&arr)
        .map_err(|_| AppError::internal("corrupt persisted sha256 state"))
}

/// Removes a local scratch/tail file, logging any unexpected error without panicking.
/// Answers whether the file is gone, removed now or not there: where it is not, a caller
/// that keeps its path can try again.
pub(crate) async fn remove_local_file(path: &std::path::Path) -> bool {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "failed to remove upload temp file");
        return false;
    }
    true
}

/// Removes every file in `dir` whose filename begins with `prefix`.
///
/// Returns `true` when `dir` is absent or when scanning `dir` and removing every matching
/// file succeeded (treating per-file `NotFound` as success), and `false` if reading the
/// directory or unlinking any matching entry failed.
pub(crate) async fn remove_files_with_prefix(dir: &std::path::Path, prefix: &str) -> bool {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(error) => {
            tracing::warn!(%error, dir = %dir.display(), "failed to scan TUS staging directory");
            return false;
        }
    };
    let mut all_ok = true;
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                if entry.file_name().to_string_lossy().starts_with(prefix)
                    && !remove_local_file(&entry.path()).await
                {
                    all_ok = false;
                }
            }
            Ok(None) => return all_ok,
            Err(error) => {
                tracing::warn!(%error, dir = %dir.display(), "failed to read TUS staging directory entry");
                return false;
            }
        }
    }
}

/// Opens a local staging file at `offset`, failing closed if `offset > 0` and the staged
/// prefix file is missing or shorter than `offset` (never silently zero-filling gaps).
pub(crate) async fn open_seekable_file(
    path: &std::path::Path,
    offset: u64,
) -> Result<tokio::fs::File, AppError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| AppError::internal(format_args!("tus staging dir: {e}")))?;
    }
    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).truncate(false);
    if offset == 0 {
        opts.create(true);
    }
    let mut file = opts
        .open(path)
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging open: {e}")))?;
    if offset > 0 {
        let len = file
            .metadata()
            .await
            .map_err(|e| AppError::internal(format_args!("tus staging stat: {e}")))?
            .len();
        if len < offset {
            return Err(AppError::internal(format_args!(
                "tus staged prefix truncated ({len} < {offset})"
            )));
        }
    }
    file.set_len(offset)
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging trunc: {e}")))?;
    tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(offset))
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging seek: {e}")))?;
    Ok(file)
}

impl super::App {
    /// Acquires a large-upload concurrency slot (server + organization), or returns `429`.
    pub(crate) fn try_acquire_large_upload_slot(&self) -> Result<LargeUploadSlot, AppError> {
        self.upload_concurrency()
            .try_acquire_large(self.store().tenant().org_id().as_deref())
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::new_id;

    use super::{remove_files_with_prefix, remove_local_file};

    #[tokio::test]
    async fn remove_files_with_prefix_reports_success_and_unlink_failures() {
        let dir = std::env::temp_dir().join(format!("fvoci-prefix-{}", new_id()));
        assert!(
            remove_files_with_prefix(&dir, "u1.").await,
            "missing directory counts as clean"
        );
        std::fs::create_dir(&dir).expect("create dir");
        let own_file = dir.join("u1.a.verify");
        let other_file = dir.join("u2.a.verify");
        let blocking_dir = dir.join("u1.blocked.verify");
        std::fs::write(&own_file, b"stale").expect("write own");
        std::fs::write(&other_file, b"other").expect("write other");
        std::fs::create_dir(&blocking_dir).expect("create blocking subdir");

        assert!(
            !remove_files_with_prefix(&dir, "u1.").await,
            "directory entry matching prefix fails unlink and reports false"
        );
        assert!(!own_file.exists(), "matching regular file was removed");
        assert!(other_file.exists(), "unrelated file kept");
        assert!(blocking_dir.exists(), "blocking subdir remains");

        std::fs::remove_dir(&blocking_dir).expect("remove blocking subdir");
        assert!(
            remove_files_with_prefix(&dir, "u1.").await,
            "retry succeeds once blocking entry is gone"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup dir");
    }

    #[tokio::test]
    async fn a_file_is_gone_once_removed_or_not_there_and_not_where_it_cannot_be() {
        let dir = std::env::temp_dir().join(format!("fvoci-{}", new_id()));
        std::fs::create_dir(&dir).expect("a scratch directory is made");
        let file = dir.join("a.part");
        std::fs::write(&file, b"spooled").expect("a scratch file is written");

        assert!(remove_local_file(&file).await, "{file:?} is removed");
        assert!(!file.exists(), "{file:?} is gone");
        assert!(remove_local_file(&file).await, "{file:?} was not there");
        // A directory is no file to unlink, whoever runs the test: its path is still there.
        assert!(
            !remove_local_file(&dir).await,
            "{dir:?} is not removed as a file"
        );
        std::fs::remove_dir(&dir).expect("the scratch directory is removed");
    }

    /// How many organizations' slots are taken and let go together, and by how many
    /// holders each: the entry of an organization was left behind only when two of its
    /// slots ended within the same few instructions. That takes holders that run at the
    /// same time, so the test is sure to tell only with more cores than holders: with
    /// fewer it may pass with the fault in as well, and waits without holding the cores.
    /// Three holders run so on a machine of four cores, which a test of a pull request
    /// has; of a thousand rounds some end together on nearly every run.
    const ROUNDS: usize = 1000;
    const HOLDERS: usize = 3;
    /// How long the rounds are begun one after another. Beside other tests a round
    /// waits for the scheduler, and a thousand of them for seconds: after this long the
    /// rounds left are let through at once, whose holders end apart and tell nothing,
    /// so that the test takes no longer on a busy machine than on an idle one.
    const TOGETHER_FOR: std::time::Duration = std::time::Duration::from_millis(50);
    /// How long the holders and the test wait for each other: a holder that ended
    /// without a slot is not waited for for ever.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
    /// A holder reads the clock once in so many waits: read in each, it would hold
    /// the ends of the holders apart.
    const WAITS_A_LOOK: u32 = 4096;

    #[test]
    fn the_slots_of_an_organization_that_end_together_leave_no_entry_of_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use super::{LargeUploadSlot, UploadConcurrency};
        use crate::config::UploadSettings;

        let slots = u32::try_from(HOLDERS).expect("few holders");
        let limiter = UploadConcurrency::new(UploadSettings {
            max_concurrent_large_uploads: slots,
            max_concurrent_large_uploads_per_org: slots,
            ..UploadSettings::default()
        });
        let orgs: Vec<String> = (0..ROUNDS).map(|_| new_id()).collect();
        // The holders of a round wait for it in a loop, not asleep: woken from a sleep
        // they would end one after the other. With no more cores than holders, or an
        // unknown number of them, the loop gives its core away.
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let wait: fn() = if cores > HOLDERS {
            std::hint::spin_loop
        } else {
            std::thread::yield_now
        };
        let started = std::time::Instant::now();
        let (holding, begun) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..HOLDERS {
                scope.spawn(|| {
                    for (round, org) in orgs.iter().enumerate() {
                        // The slot of the organization alone: the server's is let go
                        // before the round, so that the holders end on nothing else.
                        let slot = limiter.try_acquire_large(Some(org));
                        let LargeUploadSlot {
                            _server: of_server,
                            _org: of_org,
                        } = slot.expect("every holder has a slot");
                        drop(of_server);
                        holding.fetch_add(1, Ordering::SeqCst);
                        let mut waits = 0_u32;
                        while begun.load(Ordering::Acquire) <= round {
                            waits = waits.wrapping_add(1);
                            let in_time =
                                !waits.is_multiple_of(WAITS_A_LOOK) || started.elapsed() < PATIENCE;
                            assert!(in_time, "round {round} did not begin in {PATIENCE:?}");
                            wait();
                        }
                        drop(of_org);
                    }
                });
            }
            // This thread only has to see that all hold: it gives its core away meanwhile.
            for round in 0..ROUNDS {
                while holding.load(Ordering::SeqCst) < HOLDERS * (round + 1) {
                    if started.elapsed() > PATIENCE {
                        // The holders that wait for a round are let through every round
                        // first: the test fails when they have ended, and not before.
                        begun.store(ROUNDS, Ordering::Release);
                        panic!("round {round}: a holder took no slot in {PATIENCE:?}");
                    }
                    std::thread::yield_now();
                }
                if started.elapsed() > TOGETHER_FOR {
                    begun.store(ROUNDS, Ordering::Release);
                    break;
                }
                begun.store(round + 1, Ordering::Release);
            }
        });
        let kept = limiter.org_large.lock().expect("not poisoned").len();
        assert_eq!(kept, 0, "organizations left in the map of {ROUNDS}");
    }
}
