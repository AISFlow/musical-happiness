//! The writer of an archive into a temporary file of exports. The file is made, written,
//! ended and opened again off the runtime's workers, one step at a time, and each step
//! is kept by the writer while it runs: a run given up at its time waits for the step
//! under way before it removes the file ([`ArchiveWriter::discard`]), so that nothing
//! writes to a file it has let go of. The file is removed by what holds it however the
//! export ends: the step that made it until it hands it over, then the writer, then the
//! [`ExportedArchive`] it is opened as. A writer that holds its run's export slot lets
//! it go only once its file is gone.

use std::io::{BufWriter, Write as _};
use std::path::PathBuf;
use std::time::Duration;

use fvoci_model::is_portable_path;
use serde::Serialize;
use tokio::task::JoinHandle;
use zip::write::{SimpleFileOptions, ZipWriter};

use super::ExportedArchive;
use crate::app::Slot;
use crate::app::doomed::Doomed;
use crate::auth::secret::new_secret;
use crate::error::AppError;

/// How much of an entry is gathered before it is handed to the archive writer.
const WRITE_CHUNK_BYTES: usize = 1024 * 1024;

/// How long the end of a discarded writer is waited for: past it, the run answers, and
/// the closing goes on by itself, holding the slot until the step ends and the file is
/// gone.
const STEP_WAIT: Duration = Duration::from_secs(30);

/// The ZIP writer of an archive.
type Zip = ZipWriter<BufWriter<std::fs::File>>;

/// How much the entries of an archive may hold together, as written to them before
/// compression, and the error of an archive that would hold more: given the budget's
/// bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) bytes: u64,
    pub(crate) overrun: fn(u64) -> AppError,
}

/// A step of the writer a test pauses at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveStep {
    /// The making of the file.
    Create,
    /// The first write to it: the start of its first entry.
    Write,
    /// Its opening again, once ended, to be sent.
    Open,
}

/// How a step a test paused goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// As it would have.
    Go,
    /// It fails, as a step whose file the system refuses does.
    Fail,
}

/// A step a test pauses: told when the step gets there, and waiting for its word.
#[cfg(feature = "test-util")]
#[derive(Debug)]
pub(crate) struct ArchivePause {
    pub(crate) at: ArchiveStep,
    pub(crate) reached: tokio::sync::oneshot::Sender<()>,
    pub(crate) go: tokio::sync::oneshot::Receiver<Release>,
}

#[cfg(feature = "test-util")]
impl ArchivePause {
    /// Tells the test the step is here and waits for its word, on the step's thread. A
    /// test that went away lets the step go on.
    fn hold(self) -> Result<(), AppError> {
        // A test that stopped listening is told nothing.
        let _ = self.reached.send(());
        match self.go.blocking_recv() {
            Ok(Release::Fail) => Err(AppError::internal("the test failed the archive step")),
            Ok(Release::Go) | Err(_) => Ok(()),
        }
    }
}

/// What a step hands back to the writer. Dropped unread, as when the step's waiting was
/// cut off and nothing took it back, it closes the writer and then removes the file.
#[derive(Default)]
struct Handed {
    /// The ZIP writer, to go on with.
    zip: Option<Box<Zip>>,
    /// The file the step made, and what removes it.
    path: Option<Doomed>,
    /// The ended file, opened again from its start, and its size.
    opened: Option<(std::fs::File, u64)>,
}

/// Writes an archive to a temporary file. The writing and the compression are done off
/// the runtime's workers, a chunk at a time.
pub(crate) struct ArchiveWriter {
    /// The writer, away while a step runs; none before the file is made, after a
    /// failure, and once the archive is ended. Boxed: it is large, and held across
    /// every wait of the export.
    zip: Option<Box<Zip>>,
    /// The file, removed when this is dropped; none before it is made and once it is
    /// handed over as the [`ExportedArchive`].
    path: Option<Doomed>,
    /// The step under way off the runtime's workers, while one is.
    step: Option<JoinHandle<Result<Handed, AppError>>>,
    /// What is gathered for the current entry and not yet written.
    pending: Vec<u8>,
    /// What the entries hold so far, as written to them.
    written: u64,
    /// What they may hold together, if the writer is bounded.
    budget: Option<Budget>,
    /// Whether each entry is written in ZIP64, so that none is cut at 4 GiB.
    large_entries: bool,
    /// The export slot of the writer's run, if it holds it: let go only once the file
    /// is gone, however the writer ends.
    slot: Option<Slot>,
    /// Where a test pauses the writer.
    #[cfg(feature = "test-util")]
    pause: Option<ArchivePause>,
}

impl ArchiveWriter {
    /// A writer with no file yet: [`ArchiveWriter::create`] makes it.
    pub(crate) fn new() -> Self {
        Self {
            zip: None,
            path: None,
            step: None,
            pending: Vec::new(),
            written: 0,
            budget: None,
            large_entries: false,
            slot: None,
            #[cfg(feature = "test-util")]
            pause: None,
        }
    }

    /// Bounds what the entries hold together by `budget`, and writes each in ZIP64:
    /// past the budget, [`ArchiveWriter::write`] fails with its error.
    pub(crate) fn bound(&mut self, budget: Budget) {
        self.budget = Some(budget);
        self.large_entries = true;
    }

    /// Holds `slot` until the file is gone, or until [`ArchiveWriter::take_slot`].
    pub(crate) fn hold_slot(&mut self, slot: Slot) {
        self.slot = Some(slot);
    }

    /// The slot the writer holds, given back with the archive it opened.
    pub(crate) fn take_slot(&mut self) -> Option<Slot> {
        self.slot.take()
    }

    /// Pauses the writer at the step `pause` names.
    #[cfg(feature = "test-util")]
    pub(crate) fn pause(&mut self, pause: Option<ArchivePause>) {
        self.pause = pause;
    }

    /// The pause of the step `at`, if a test set it there.
    #[cfg(feature = "test-util")]
    fn pause_at(&mut self, at: ArchiveStep) -> Option<ArchivePause> {
        self.pause.take_if(|pause| pause.at == at)
    }

    /// Makes the archive's file, named afresh with `extension`, in `directory`, which is
    /// made if it is not there. The step that makes the file removes it if its waiting
    /// is cut off before it hands the file over.
    pub(crate) async fn create(
        &mut self,
        directory: PathBuf,
        extension: &str,
    ) -> Result<(), AppError> {
        let name = format!("{}.{extension}", new_secret());
        #[cfg(feature = "test-util")]
        let pause = self.pause_at(ArchiveStep::Create);
        self.step(move || {
            #[cfg(feature = "test-util")]
            if let Some(pause) = pause {
                pause.hold()?;
            }
            std::fs::create_dir_all(&directory).map_err(|error| io_error(&error))?;
            let path = directory.join(name);
            let file = std::fs::File::create(&path).map_err(|error| io_error(&error))?;
            Ok(Handed {
                zip: Some(Box::new(ZipWriter::new(BufWriter::new(file)))),
                path: Some(Doomed::file(path)),
                opened: None,
            })
        })
        .await
        .map(drop)
    }

    /// Starts a new entry, compressed with DEFLATE, at `name`, which must be of names every
    /// system takes, in NFC ([`is_portable_path`]): an internal error otherwise. The writer
    /// marks a name outside ASCII as UTF-8 (bit 11), and writes the entry in ZIP64 once
    /// it is bounded ([`ArchiveWriter::bound`]).
    pub(crate) async fn start_entry(&mut self, name: &str) -> Result<(), AppError> {
        if !is_portable_path(name) {
            return Err(AppError::internal(format_args!(
                "the archive entry {name:?} is no name every system takes"
            )));
        }
        self.flush().await?;
        let name = name.to_owned();
        let large = self.large_entries;
        self.blocking(move |zip| {
            let options = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .large_file(large);
            zip.start_file(name, options).map_err(|error| {
                AppError::internal(format_args!("cannot create archive entry: {error}"))
            })
        })
        .await
    }

    /// Checks whether `extra` additional bytes would stay within the writer's budget
    /// without writing them yet (used while spooling a secondary entry to disk before
    /// copying it into the archive).
    pub(crate) fn check_budget(&self, extra: u64) -> Result<(), AppError> {
        if let Some(budget) = self.budget
            && self.written.saturating_add(extra) > budget.bytes
        {
            return Err((budget.overrun)(budget.bytes));
        }
        Ok(())
    }

    /// Writes bytes to the current entry.
    ///
    /// # Errors
    ///
    /// The budget's error once the entries would hold more than it
    /// ([`ArchiveWriter::bound`]), with nothing of `bytes` written; and the error of
    /// writing.
    pub(crate) async fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        let written = self
            .written
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if let Some(budget) = self.budget
            && written > budget.bytes
        {
            return Err((budget.overrun)(budget.bytes));
        }
        self.written = written;
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= WRITE_CHUNK_BYTES {
            self.flush().await?;
        }
        Ok(())
    }

    /// Writes one JSONL line wrapping `value` under `line_type`, serialized in a single
    /// pass without materializing an intermediate `serde_json::Value`.
    pub(crate) async fn write_line(
        &mut self,
        line_type: &str,
        value: &impl Serialize,
    ) -> Result<(), AppError> {
        #[derive(Serialize)]
        struct BorrowedArchiveLine<'a, T: Serialize + ?Sized> {
            #[serde(rename = "type")]
            line_type: &'a str,
            data: &'a T,
        }
        let line = BorrowedArchiveLine {
            line_type,
            data: value,
        };
        let mut bytes = serde_json::to_vec(&line).map_err(|error| {
            AppError::internal(format_args!("cannot encode archive line: {error}"))
        })?;
        bytes.push(b'\n');
        self.write(&bytes).await
    }

    /// Writes what is gathered.
    async fn flush(&mut self) -> Result<(), AppError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::take(&mut self.pending);
        self.blocking(move |zip| {
            zip.write_all(&bytes).map_err(|error| {
                AppError::internal(format_args!("cannot write archive entry: {error}"))
            })
        })
        .await
    }

    /// Ends the archive: its directory, and what is buffered. The file stays the
    /// writer's until [`ArchiveWriter::open`].
    pub(crate) async fn finish(&mut self) -> Result<(), AppError> {
        self.flush().await?;
        let zip = self
            .zip
            .take()
            .ok_or_else(|| AppError::internal("the archive writer failed before"))?;
        self.step(move || {
            (*zip)
                .finish()
                .and_then(|mut file| file.flush().map_err(Into::into))
                .map_err(|error| {
                    AppError::internal(format_args!("cannot finish archive: {error}"))
                })?;
            Ok(Handed::default())
        })
        .await
        .map(drop)
    }

    /// The ended archive, opened again from its start: the file goes with it.
    pub(crate) async fn open(&mut self) -> Result<ExportedArchive, AppError> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| AppError::internal("the archive has no file"))?
            .path()
            .to_owned();
        #[cfg(feature = "test-util")]
        let pause = self.pause_at(ArchiveStep::Open);
        let opened = self
            .step(move || {
                #[cfg(feature = "test-util")]
                if let Some(pause) = pause {
                    pause.hold()?;
                }
                let file = std::fs::File::open(&path).map_err(|error| io_error(&error))?;
                let size = file.metadata().map_err(|error| io_error(&error))?.len();
                Ok(Handed {
                    opened: Some((file, size)),
                    ..Handed::default()
                })
            })
            .await?;
        let (file, size) =
            opened.ok_or_else(|| AppError::internal("the archive was not opened again"))?;
        let path = self
            .path
            .take()
            .ok_or_else(|| AppError::internal("the archive has no file"))?;
        Ok(ExportedArchive::new(
            tokio::fs::File::from_std(file),
            size,
            path,
        ))
    }

    /// Ends a writer whose export failed or was given up, and removes its file, and
    /// waits for that ([`Left::close`]) for at most [`STEP_WAIT`]. The closing runs on a
    /// task of its own, so neither that wait nor a dropped request lets the slot go
    /// before the file is gone.
    pub(crate) async fn discard(mut self) {
        let closing = tokio::spawn(self.left().close());
        match tokio::time::timeout(STEP_WAIT, closing).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "the closing of a discarded archive failed"),
            Err(_) => tracing::warn!("a step of a discarded archive outlasted its wait"),
        }
    }

    /// What the writer leaves to close, taken from it.
    fn left(&mut self) -> Left {
        Left {
            zip: self.zip.take(),
            path: self.path.take(),
            step: self.step.take(),
            slot: self.slot.take(),
        }
    }

    /// Runs `work` on the writer off the runtime's workers. A writer that fails is
    /// dropped there: dropping one ends the archive, which writes.
    async fn blocking(
        &mut self,
        work: impl FnOnce(&mut Zip) -> Result<(), AppError> + Send + 'static,
    ) -> Result<(), AppError> {
        let mut zip = self
            .zip
            .take()
            .ok_or_else(|| AppError::internal("the archive writer failed before"))?;
        #[cfg(feature = "test-util")]
        let pause = self.pause_at(ArchiveStep::Write);
        self.step(move || {
            #[cfg(feature = "test-util")]
            if let Some(pause) = pause {
                pause.hold()?;
            }
            work(&mut zip)?;
            Ok(Handed {
                zip: Some(zip),
                ..Handed::default()
            })
        })
        .await
        .map(drop)
    }

    /// Runs the step `work` off the runtime's workers, kept by the writer until it ends,
    /// and takes back what it hands over; the file it opened, if it opened it.
    async fn step(
        &mut self,
        work: impl FnOnce() -> Result<Handed, AppError> + Send + 'static,
    ) -> Result<Option<(std::fs::File, u64)>, AppError> {
        let step = self.step.insert(tokio::task::spawn_blocking(work));
        let ended = step.await;
        self.step = None;
        let handed = ended
            .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))??;
        Ok(self.take_back(handed))
    }

    /// Takes back what a step handed over: the writer and the file; the file it opened
    /// is returned.
    fn take_back(&mut self, handed: Handed) -> Option<(std::fs::File, u64)> {
        let Handed { zip, path, opened } = handed;
        if zip.is_some() {
            self.zip = zip;
        }
        if path.is_some() {
            self.path = path;
        }
        opened
    }
}

impl Drop for ArchiveWriter {
    /// A writer left unended, as when its request is dropped, is closed as a discarded
    /// one is, on a task of its own: its file is not removed under a step still under
    /// way, and its slot is held until the file is gone.
    fn drop(&mut self) {
        let left = self.left();
        if left.zip.is_none() && left.path.is_none() && left.step.is_none() {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn(left.close())),
            Err(_) => drop(left),
        }
    }
}

/// What a writer leaves to close when it ends without its archive.
struct Left {
    zip: Option<Box<Zip>>,
    path: Option<Doomed>,
    step: Option<JoinHandle<Result<Handed, AppError>>>,
    slot: Option<Slot>,
}

impl Left {
    /// Waits for the step under way, however long it takes, so that nothing writes to
    /// the file after; then closes the writer, removes the file and waits for that, a
    /// removal that fails tried again ([`Doomed::remove_patiently`]), and lets the slot
    /// go.
    async fn close(mut self) {
        if let Some(step) = self.step.take() {
            match step.await {
                Ok(Ok(Handed { zip, path, .. })) => {
                    self.zip = zip.or(self.zip.take());
                    self.path = path.or(self.path.take());
                }
                Ok(Err(error)) => {
                    tracing::debug!(%error, "a step of a discarded archive failed");
                }
                Err(error) => tracing::warn!(%error, "a step of a discarded archive failed"),
            }
        }
        if let Some(zip) = self.zip.take() {
            // Dropping a writer ends its archive, which writes.
            if let Err(error) = tokio::task::spawn_blocking(move || drop(zip)).await {
                tracing::warn!(%error, "the writer of a discarded archive did not close");
            }
        }
        if let Some(path) = self.path.take() {
            path.remove_patiently().await;
        }
        drop(self.slot.take());
    }
}

/// A temporary file that cannot be written or read: the server's failure.
pub(super) fn io_error(error: &std::io::Error) -> AppError {
    AppError::internal(format_args!("cannot write the archive: {error}"))
}
