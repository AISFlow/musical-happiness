//! Temporary files and directories that go however the work that made them ends.
//!
//! A request whose client goes away is dropped where it waits; the code after that
//! point, which would have removed what it wrote, never runs. A [`Doomed`] path is
//! removed when it is dropped, off the runtime's worker threads.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long after a removal that failed it is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(1);

/// A temporary file or directory, removed when this is dropped.
#[derive(Debug)]
pub(crate) struct Doomed {
    path: PathBuf,
    kind: Kind,
    /// Whether [`Doomed::remove`] failed: the drop tries again after [`RETRY_AFTER`].
    retry: bool,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    File,
    Directory,
}

impl Doomed {
    /// A file to be removed.
    pub(crate) fn file(path: PathBuf) -> Self {
        Self {
            path,
            kind: Kind::File,
            retry: false,
        }
    }

    /// A directory to be removed with what it holds.
    pub(crate) fn directory(path: PathBuf) -> Self {
        Self {
            path,
            kind: Kind::Directory,
            retry: false,
        }
    }

    /// Where the file or the directory to be removed is.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Removes the path now, and waits for it: the end of work that went as planned.
    /// If the waiting is dropped, the drop removes the path as ever; if the removal
    /// fails for another reason than the path being gone, the drop tries again a little
    /// later, and what a stopped server leaves is removed when it starts again.
    pub(crate) async fn remove(mut self) {
        let removed = match self.kind {
            Kind::File => tokio::fs::remove_file(&self.path).await,
            Kind::Directory => tokio::fs::remove_dir_all(&self.path).await,
        };
        if report(&self.path, removed) {
            self.path = PathBuf::new();
        } else {
            self.retry = true;
        }
    }
}

/// Whether the path is gone: logs a removal that failed for another reason than the
/// path being gone already.
fn report(path: &Path, removed: std::io::Result<()>) -> bool {
    match removed {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "a temporary file could not be removed");
            false
        }
    }
}

impl Drop for Doomed {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.path);
        // Removed already.
        if path.as_os_str().is_empty() {
            return;
        }
        let kind = self.kind;
        let remove = move || {
            let removed = match kind {
                Kind::File => std::fs::remove_file(&path),
                Kind::Directory => std::fs::remove_dir_all(&path),
            };
            report(&path, removed);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) if self.retry => {
                drop(runtime.spawn(async move {
                    tokio::time::sleep(RETRY_AFTER).await;
                    if let Err(error) = tokio::task::spawn_blocking(remove).await {
                        tracing::warn!(%error, "a temporary file's removal did not end");
                    }
                }));
            }
            Ok(runtime) => {
                runtime.spawn_blocking(remove);
            }
            Err(_) => remove(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_dropped_path_is_removed() {
        let directory = std::env::temp_dir().join(format!("doomed-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("inside")).expect("a directory");
        let file = directory.join("file");
        std::fs::write(&file, b"x").expect("a file");

        drop(Doomed::file(file.clone()));
        drop(Doomed::directory(directory.join("inside")));
        for _ in 0..100 {
            if !file.exists() && !directory.join("inside").exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!file.exists(), "the file went");
        assert!(!directory.join("inside").exists(), "the directory went");
        std::fs::remove_dir_all(&directory).expect("cleaned up");
    }

    /// A removal that fails for another reason than the path being gone is tried again
    /// a little later: here a directory stood where the file was, and the file is there
    /// by the time of the second try.
    #[tokio::test]
    async fn a_path_that_could_not_be_removed_is_tried_again() {
        let directory = std::env::temp_dir().join(format!("doomed-again-{}", std::process::id()));
        let file = directory.join("archive");
        std::fs::create_dir_all(file.join("inside")).expect("a directory in the file's place");

        Doomed::file(file.clone()).remove().await;
        assert!(file.is_dir(), "a directory is no file to remove");
        std::fs::remove_dir_all(&file).expect("the directory went");
        std::fs::write(&file, b"x").expect("a file");
        for _ in 0..500 {
            if !file.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!file.exists(), "the file went at the second try");
        std::fs::remove_dir_all(&directory).expect("cleaned up");
    }
}
