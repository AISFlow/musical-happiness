//! Who uses the containers of the tests: each run of the tests claims them, and the last to
//! leave stops the ones a run started.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::stop;
use crate::steps::say;

/// The containers this run uses, and where the runs of all checkouts on this machine
/// meet to share them: per container, a lock that every run using it holds shared, a
/// lock held while a run starts or stops it, and a mark saying a test run started it.
///
/// Dropped at the end of the run (after it passed or failed, after a panic, and after
/// Ctrl-C, `steps::catch_interrupts`), it lets go of each container, the last first. A
/// run that is the last to use a marked container stops it and takes the mark away; one
/// that another run still uses is left to that run; one without the mark ran before any
/// test run started it and is left running.
#[derive(Debug)]
pub(crate) struct Uses {
    /// Where the locks and the marks are.
    meeting: PathBuf,
    /// The containers in use, with the shared lock this run holds on each.
    pub(super) held: Vec<(String, File)>,
    /// Stops a container: `docker stop`, or what a test puts in its place.
    stop: fn(&str) -> Result<()>,
}

/// What a run did with a container it let go of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Release {
    /// It was the last to use the container that a test run had started, and stopped it.
    Stopped,
    /// Another run still uses it, and stops it if it is the last.
    LeftToOthers,
    /// No test run started it: it ran before, and runs on.
    LeftRunning,
}

impl Uses {
    /// The uses of a run, meeting the other runs in a folder of the system's temporary
    /// folder, which the checkouts on this machine share.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be made.
    pub(crate) fn new() -> Result<Self> {
        Self::meeting_in(std::env::temp_dir().join("fvoci-xtask-containers"), stop)
    }

    pub(super) fn meeting_in(meeting: PathBuf, stop: fn(&str) -> Result<()>) -> Result<Self> {
        std::fs::create_dir_all(&meeting)
            .with_context(|| format!("making {}", meeting.display()))?;
        Ok(Self {
            meeting,
            held: Vec::new(),
            stop,
        })
    }

    fn file(&self, name: &str, kind: &str) -> PathBuf {
        self.meeting.join(format!("{name}.{kind}"))
    }

    /// Starts using the container `name`, and returns the lock of its starting and
    /// stopping, held until it is dropped.
    pub(super) fn claim(&mut self, name: &str) -> Result<File> {
        let setup = self.lock_setup(name)?;
        let used = open_lock(&self.file(name, "use"))?;
        // Never long: a run takes this exclusively only while it holds `setup`.
        used.lock_shared()
            .with_context(|| format!("taking the use of {name}"))?;
        self.held.push((name.to_owned(), used));
        Ok(setup)
    }

    /// Waits for the lock of the starting and stopping of the container `name`, held
    /// until it is dropped: for what else must not be done to it by two runs at once.
    pub(super) fn lock_setup(&self, name: &str) -> Result<File> {
        let setup = open_lock(&self.file(name, "setup"))?;
        setup
            .lock()
            .with_context(|| format!("waiting for other runs to set up {name}"))?;
        Ok(setup)
    }

    /// Marks the container `name` as started by a test run.
    pub(super) fn mark_started(&self, name: &str) -> Result<()> {
        let mark = self.file(name, "started");
        File::create(&mark).with_context(|| format!("marking {}", mark.display()))?;
        Ok(())
    }

    /// Lets go of the container `name`, whose shared lock `used` is, and stops it if
    /// this run is the last to use it and a test run started it.
    pub(super) fn release(&self, name: &str, used: &File) -> Result<Release> {
        let setup = open_lock(&self.file(name, "setup"))?;
        setup.lock()?;
        // Turned into the exclusive lock if no other run holds it shared. Nobody takes
        // it meanwhile: a run takes it only while it holds `setup`.
        match used.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Release::LeftToOthers),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let mark = self.file(name, "started");
        if !mark.exists() {
            return Ok(Release::LeftRunning);
        }
        (self.stop)(name)?;
        std::fs::remove_file(&mark).with_context(|| format!("removing {}", mark.display()))?;
        Ok(Release::Stopped)
    }
}

impl Drop for Uses {
    /// Lets go of the containers. Waiting for `docker stop` is what this task does at
    /// its end anyway; a container that cannot be stopped is reported.
    fn drop(&mut self) {
        let held = std::mem::take(&mut self.held);
        for (name, used) in held.into_iter().rev() {
            match self.release(&name, &used) {
                Ok(Release::Stopped) => say(&format!(
                    "    {name}: stopped, as a test run started it and this run used it last"
                )),
                Ok(Release::LeftToOthers) => say(&format!(
                    "    {name}: another run still uses it; the last one stops it"
                )),
                Ok(Release::LeftRunning) => {
                    say(&format!("    {name}: it ran before; left running"));
                }
                Err(error) => say(&format!("    {name}: could not be stopped: {error:#}")),
            }
        }
    }
}

fn open_lock(path: &Path) -> Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))
}
