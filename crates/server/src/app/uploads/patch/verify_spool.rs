//! RAII spool-file guard for `> 10 MiB` checksummed TUS `PATCH` verification.
//!
//! Guarantees that lease-scoped `{tmp_dir}/tus-verify/{upload_id}.{patch_lease}.verify`
//! files are unlinked on early return, I/O failure, idle timeout, or client disconnect
//! (future drop), and only disarms once explicit async removal completes.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt as _;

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
    pub(super) const fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    /// Path to the guarded spool file on disk.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Removes the spool file asynchronously and disarms the guard only once removal
    /// completes so cancellation mid-unlink still falls back to [`Drop`].
    pub(super) async fn remove(mut self) {
        remove_local_file(&self.path).await;
        self.active = false;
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

/// An open `tus-verify` spool file paired with its [`VerifySpoolGuard`].
///
/// `file` is declared before `guard` so the OS handle closes before `Drop` unlinks `path`.
#[derive(Debug)]
pub(super) struct OpenVerifySpool {
    file: File,
    guard: VerifySpoolGuard,
}

impl OpenVerifySpool {
    /// Creates `path`, arms its [`VerifySpoolGuard`], and flushes `mem` followed by `chunk`.
    pub(super) async fn create(
        path: PathBuf,
        mem: &mut Vec<u8>,
        chunk: &[u8],
    ) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| AppError::internal(format_args!("verify spool dir: {e}")))?;
        }
        let guard = VerifySpoolGuard::new(path);
        let mut file = File::create(guard.path())
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool create: {e}")))?;
        file.write_all(mem)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool flush: {e}")))?;
        file.write_all(chunk)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool write: {e}")))?;
        *mem = Vec::new();
        Ok(Self { file, guard })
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
            let _guard = VerifySpoolGuard::new(path.clone());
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
}
