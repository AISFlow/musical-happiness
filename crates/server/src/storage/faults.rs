//! Failures to make a file backend have, for the tests of what the server does when the
//! file storage fails (the feature `test-util`).

use std::ops::Range;
use std::sync::Mutex;

use super::{FileBackend, OpenedFile, StorageError};
use crate::metrics::{FilesBackend, Metrics};

/// Opaque metrics handle carried by [`FileBackend::Faulty`] under `test-util`.
#[derive(Debug, Clone, Default)]
pub struct FaultyMetrics(pub(super) Option<(Metrics, FilesBackend)>);

impl FileBackend {
    /// The failures a test can ask this backend for, if it is one that takes them.
    pub fn faults(&self) -> Option<&Faults> {
        match self {
            Self::Faulty(_, faults, _) => Some(faults),
            _ => None,
        }
    }

    /// Which storage backend kind this handle ultimately drives.
    pub(super) fn backend_kind(&self) -> FilesBackend {
        match self {
            Self::Local(_) => FilesBackend::Local,
            Self::S3(_) => FilesBackend::S3,
            Self::Faulty(inner, _, _) => inner.backend_kind(),
        }
    }

    pub(super) fn with_multipart_metrics(self, metrics: Metrics) -> Self {
        match self {
            Self::Local(files) => Self::Local(files),
            Self::S3(files) => Self::S3(files.measured_multipart(metrics)),
            Self::Faulty(inner, faults, measured) => Self::Faulty(
                Box::new(inner.with_multipart_metrics(metrics)),
                faults,
                measured,
            ),
        }
    }
}

/// An operation of a file backend that can be made to fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultyOp {
    /// [`FileBackend::write`](super::FileBackend::write), failing before it writes.
    Write,
    /// [`FileBackend::write`](super::FileBackend::write), failing after it wrote: as
    /// when the object store took the object and its answer was lost.
    WriteAnswerLost,
    /// [`FileBackend::copy`](super::FileBackend::copy).
    Copy,
    /// [`FileBackend::delete`](super::FileBackend::delete).
    Delete,
}

/// One [`FileBackend::open`] call recorded by [`Faults`] during tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedOpen {
    /// Storage object path opened.
    pub path: String,
    /// Byte range requested, or `None` when the whole object was opened.
    pub range: Option<Range<u64>>,
}

/// The failures a test asks for: how many calls to skip, then how many of the next calls
/// of each operation fail. None at first. Also optionally records `FileBackend::open`
/// byte ranges when requested by tests.
#[derive(Debug, Default)]
pub struct Faults {
    left: Mutex<Vec<(FaultyOp, u32, u32)>>,
    recorded_opens: Mutex<Option<Vec<RecordedOpen>>>,
}

impl Faults {
    /// Makes the next `times` calls of `op` fail, in place of what was asked before.
    ///
    /// # Panics
    ///
    /// Panics if a test panicked while it held the faults.
    pub fn fail(&self, op: FaultyOp, times: u32) {
        self.fail_after(op, 0, times);
    }

    /// Lets `skip` calls of `op` succeed, then makes the next `times` calls fail, in place
    /// of what was asked before.
    ///
    /// # Panics
    ///
    /// Panics if a test panicked while it held the faults.
    pub fn fail_after(&self, op: FaultyOp, skip: u32, times: u32) {
        let mut left = self.left.lock().expect("the faults are not poisoned");
        left.retain(|(other, _, _)| *other != op);
        left.push((op, skip, times));
    }

    /// Fails a call of `op` if one is asked for, counting it.
    pub(super) fn check(&self, op: FaultyOp, path: &str) -> Result<(), StorageError> {
        let mut left = self.left.lock().expect("the faults are not poisoned");
        match left
            .iter_mut()
            .find(|(other, _, times)| *other == op && *times > 0)
        {
            Some((_, skip, _)) if *skip > 0 => {
                *skip -= 1;
                Ok(())
            }
            Some((_, _, times)) => {
                *times -= 1;
                Err(StorageError::Io(std::io::Error::other(format!(
                    "a failure the test asked for: {op:?} {path}"
                ))))
            }
            None => Ok(()),
        }
    }

    /// Begins recording `(path, range)` for every subsequent [`FileBackend::open`] call,
    /// discarding any previously recorded entries.
    ///
    /// # Panics
    ///
    /// Panics if a test panicked while holding the recorder lock.
    pub fn record_opens(&self) {
        *self
            .recorded_opens
            .lock()
            .expect("the open recorder is not poisoned") = Some(Vec::new());
    }

    /// Returns all [`RecordedOpen`] entries recorded since [`Self::record_opens`] (or the
    /// last [`Self::take_opens`]), keeping recording enabled.
    ///
    /// # Panics
    ///
    /// Panics if a test panicked while holding the recorder lock.
    pub fn take_opens(&self) -> Vec<RecordedOpen> {
        let mut recorded = self
            .recorded_opens
            .lock()
            .expect("the open recorder is not poisoned");
        recorded.as_mut().map_or_default(std::mem::take)
    }

    /// Delegates [`FileBackend::open`] while recording `(path, range)` when enabled.
    pub(super) async fn open(
        &self,
        inner: &FileBackend,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Result<OpenedFile, StorageError> {
        {
            let mut recorded = self
                .recorded_opens
                .lock()
                .expect("the open recorder is not poisoned");
            if let Some(log) = recorded.as_mut() {
                log.push(RecordedOpen {
                    path: path.to_owned(),
                    range: range.clone(),
                });
            }
        }
        Box::pin(inner.open(path, range)).await
    }
}
