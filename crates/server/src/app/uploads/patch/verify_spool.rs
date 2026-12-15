//! RAII spool-file guard for `> 10 MiB` checksummed TUS `PATCH` verification.
//!
//! Guarantees that lease-scoped `{tmp_dir}/tus-verify/{upload_id}.{patch_lease}.verify`
//! files are created atomically with `create_new(true)` alongside their guard inside one
//! `spawn_blocking` call, unlinked on early return, I/O failure, idle timeout, or client
//! disconnect (future drop), and only disarmed once explicit async removal succeeds.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::fs::File;
use tokio::io::AsyncWriteExt as _;
use tokio::task::JoinHandle;

use crate::app::upload_limits::remove_local_file;
use crate::error::AppError;

/// RAII guard owning one lease-scoped `tus-verify` spool file on disk.
#[derive(Debug)]
#[must_use = "hold the verify spool guard until explicit removal completes"]
pub(super) struct VerifySpoolGuard {
    path: PathBuf,
    active: bool,
}

impl VerifySpoolGuard {
    /// Arms a new drop guard for `path`.
    pub(super) const fn arm(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    /// Path to the guarded spool file on disk.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(test)]
    pub(super) const fn is_active(&self) -> bool {
        self.active
    }

    /// Attempts to remove the spool file asynchronously, disarming the guard only when
    /// `remove_local_file` succeeds (`Ok` or `NotFound`). Returns `true` if removed.
    pub(super) async fn try_remove(&mut self) -> bool {
        if remove_local_file(&self.path).await {
            self.active = false;
            true
        } else {
            tracing::warn!(
                path = %self.path.display(),
                "verify spool unlink failed; retaining active guard"
            );
            false
        }
    }

    /// Removes the spool file asynchronously and disarms the guard only once removal
    /// succeeds so cancellation mid-unlink or a transient unlink failure falls back to
    /// [`Drop`].
    pub(super) async fn remove(mut self) {
        let _ = self.try_remove().await;
    }
}

impl Drop for VerifySpoolGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let path = std::mem::take(&mut self.path);
        if path.as_os_str().is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                remove_local_file(&path).await;
            });
        } else if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(
                %error,
                path = %path.display(),
                "failed to remove verify spool file on drop"
            );
        }
    }
}

/// Drop watcher ensuring an in-flight `spawn_blocking` spool creation cannot leave an
/// orphan file behind if the awaiting future is cancelled before `JoinHandle` resolves.
struct PendingCreateGuard {
    handle: Option<JoinHandle<Result<(File, VerifySpoolGuard), AppError>>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for PendingCreateGuard {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move {
                if let Ok(Ok((file, guard))) = handle.await {
                    drop(file);
                    guard.remove().await;
                }
            });
        }
    }
}

/// An open `tus-verify` spool file paired with its [`VerifySpoolGuard`].
///
/// `file` is declared before `guard` so the OS handle closes before `Drop` unlinks `path`.
#[derive(Debug)]
pub(super) struct OpenVerifySpool {
    file: File,
    guard: VerifySpoolGuard,
}

impl OpenVerifySpool {
    /// Atomically creates `path` with `create_new(true)` and arms its [`VerifySpoolGuard`]
    /// inside a single `spawn_blocking` call, then flushes `mem` followed by `chunk`.
    pub(super) async fn create(
        path: PathBuf,
        mem: &mut Vec<u8>,
        chunk: &[u8],
    ) -> Result<Self, AppError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let bg_cancelled = Arc::clone(&cancelled);
        let handle =
            tokio::task::spawn_blocking(move || create_spool_blocking(path, &bg_cancelled));
        let mut pending = PendingCreateGuard {
            handle: Some(handle),
            cancelled,
        };
        let joined = pending
            .handle
            .as_mut()
            .expect("pending handle just initialized")
            .await;
        pending.handle = None;
        let (file, guard) = joined
            .map_err(|e| AppError::internal(format_args!("verify spool task failed: {e}")))??;
        let mut open = Self { file, guard };
        open.file
            .write_all(mem)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool flush: {e}")))?;
        open.file
            .write_all(chunk)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool write: {e}")))?;
        *mem = Vec::new();
        Ok(open)
    }

    /// Appends `chunk` to the open spool file.
    pub(super) async fn write_all(&mut self, chunk: &[u8]) -> Result<(), AppError> {
        self.file
            .write_all(chunk)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool write: {e}")))
    }

    /// Flushes and closes the write handle, returning the armed [`VerifySpoolGuard`].
    pub(super) async fn finish(mut self) -> Result<VerifySpoolGuard, AppError> {
        self.file
            .flush()
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool flush: {e}")))?;
        drop(self.file);
        Ok(self.guard)
    }

    /// Closes the write handle and asynchronously deletes the spool file.
    pub(super) async fn remove(self) {
        drop(self.file);
        self.guard.remove().await;
    }
}

fn create_spool_blocking(
    path: PathBuf,
    cancelled: &AtomicBool,
) -> Result<(File, VerifySpoolGuard), AppError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(AppError::internal("verify spool creation cancelled"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| AppError::internal(format_args!("verify spool dir: {e}")))?;
    }
    let std_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| AppError::internal(format_args!("verify spool create: {e}")))?;
    let mut guard = VerifySpoolGuard::arm(path);
    if cancelled.load(Ordering::Acquire) {
        drop(std_file);
        match std::fs::remove_file(guard.path()) {
            Ok(()) => guard.active = false,
            Err(error) if error.kind() == ErrorKind::NotFound => guard.active = false,
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %guard.path().display(),
                    "failed to unlink cancelled verify spool file synchronously"
                );
            }
        }
        return Err(AppError::internal("verify spool creation cancelled"));
    }
    Ok((File::from_std(std_file), guard))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fvoci_model::new_id;

    use super::{OpenVerifySpool, VerifySpoolGuard};

    fn scratch_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("fvoci-verify-spool-{}", new_id()));
        std::fs::create_dir_all(&dir).expect("scratch dir created");
        dir
    }

    #[test]
    fn drop_outside_runtime_removes_armed_spool_file_sync() {
        let dir = scratch_dir();
        let path = dir.join("sync-drop.verify");
        std::fs::write(&path, b"payload").expect("write spool");

        {
            let _guard = VerifySpoolGuard::arm(path.clone());
        }
        assert!(!path.exists(), "sync drop must unlink {}", path.display());
        std::fs::remove_dir_all(&dir).expect("remove scratch dir");
    }

    #[tokio::test]
    async fn drop_inside_runtime_removes_spool_file_and_explicit_remove_disarms() {
        let dir = scratch_dir();

        // 1. Dropping an armed OpenVerifySpool (client disconnect / error) unlinks the file.
        let dropped_path = dir.join("dropped.verify");
        let mut mem = b"first-part".to_vec();
        let open = OpenVerifySpool::create(dropped_path.clone(), &mut mem, b"-second")
            .await
            .expect("create spool");
        assert!(mem.is_empty(), "memory buffer drained into spool");
        assert!(dropped_path.exists(), "spool file exists while open");
        drop(open);

        let gone = tokio::time::timeout(Duration::from_secs(2), async {
            while dropped_path.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(gone.is_ok(), "dropped OpenVerifySpool must remove file");

        // 2. Explicit finish() transfers the armed guard; remove() removes and disarms it.
        let finished_path = dir.join("finished.verify");
        let mut mem2 = b"verified".to_vec();
        let open2 = OpenVerifySpool::create(finished_path.clone(), &mut mem2, b"-tail")
            .await
            .expect("create second spool");
        let guard = open2.finish().await.expect("finish spool");
        assert_eq!(guard.path(), finished_path.as_path());
        assert!(
            finished_path.exists(),
            "file stays until explicitly removed"
        );
        guard.remove().await;
        assert!(!finished_path.exists(), "explicit remove unlinks file");

        std::fs::remove_dir_all(&dir).expect("remove scratch dir");
    }

    #[tokio::test]
    async fn failed_unlink_retains_active_guard_and_create_new_refuses_clobber() {
        let dir = scratch_dir();

        // Unlinking a directory fails with EISDIR; guard must stay active.
        let non_file = dir.join("not-a-file.verify");
        std::fs::create_dir(&non_file).expect("create blocking dir");
        let mut guard = VerifySpoolGuard::arm(non_file.clone());
        assert!(
            !guard.try_remove().await,
            "try_remove must report false when unlink fails"
        );
        assert!(
            guard.is_active(),
            "guard must remain active after failed unlink"
        );
        // Replace directory with a regular file before dropping so Drop removes it cleanly.
        std::fs::remove_dir(&non_file).expect("remove blocking dir");
        std::fs::write(&non_file, b"retry").expect("write regular file");
        drop(guard);
        let gone = tokio::time::timeout(Duration::from_secs(2), async {
            while non_file.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(gone.is_ok(), "retained active guard must unlink on drop");

        // `create_new(true)` refuses to truncate an existing spool file.
        let existing = dir.join("existing.verify");
        std::fs::write(&existing, b"keep-me").expect("write existing file");
        let mut mem = b"new".to_vec();
        let err = OpenVerifySpool::create(existing.clone(), &mut mem, b"data")
            .await
            .expect_err("create_new must fail on existing file");
        assert_eq!(err.status(), 500);
        assert_eq!(
            std::fs::read(&existing).expect("existing preserved"),
            b"keep-me"
        );

        // Dropping `OpenVerifySpool::create` future before completion must not orphan files.
        for idx in 0..8 {
            let cancel_path = dir.join(format!("cancelled-{idx}.verify"));
            let mut cancel_mem = b"abc".to_vec();
            let fut = OpenVerifySpool::create(cancel_path.clone(), &mut cancel_mem, b"def");
            let mut pinned = Box::pin(fut);
            // Poll once to schedule `spawn_blocking`, then drop immediately.
            let _ = futures_util::poll!(&mut pinned);
            drop(pinned);
            let clean = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                while cancel_path.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            assert!(
                clean.is_ok(),
                "cancelled create must never leave orphan {}",
                cancel_path.display()
            );
        }

        std::fs::remove_dir_all(&dir).expect("remove scratch dir");
    }
}
