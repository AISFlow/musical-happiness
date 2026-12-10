//! What confines a child process that reads a file a tenant sent, shared by every reader
//! that reads in a child: the text of a PDF (`fvoci-pdf-text`) and the collection of an
//! Anki deck (`fvoci-anki-collection`).
//!
//! A reader's child is a boundary of authority as well as of resources: a file that
//! takes over the reader finds a process that can reach nothing but its own pipes. The
//! child confines itself in five steps ([`Steps`]), each before what it guards against
//! could happen:
//!
//! 1. it closes every descriptor above 2, first thing;
//! 2. it has the kernel kill it when its parent ends, and ends if its parent is not the
//!    process that wrote the request ([`Steps::orphaned`]);
//! 3. it has the kernel's out-of-memory killer take it before the server (on Linux, its
//!    `oom_score_adj` raised to the most, [`OOM_SCORE_ADJ`]), and holds itself to the
//!    limits of its resources ([`Resources`]) and to no new process ([`Steps::hold`]);
//! 4. once it has read the file: no new privileges, and Landlock, where the kernel has
//!    it, shuts it out of every file, of TCP and of other processes;
//! 5. a filter of system calls lets through what reading needs of the kernel and kills
//!    the child at any other call ([`Steps::shut`] takes 4 and 5).
//!
//! Only then does it hand the file to its reader. Steps 1, 2, 4 and 5 are Linux's: the
//! filter on `x86_64` and `aarch64`, and on no other architecture does a child read;
//! Landlock from kernel 5.13, best effort: a second wall behind the filter where the
//! kernel has it, and none where it has not (a child reads there, filtered alone, and
//! says so: [`Confinement::landlock_abi`]). On Unix other than Linux
//! (macOS, the machines of developers) a child does not set `RLIMIT_AS`, which macOS does
//! not enforce, and is held to the limits of its resources alone ([`Confinement`] says
//! which holds on a host, as a child reports it). Elsewhere than Unix the crate does not
//! build.
//!
//! The parent's half is the thread it starts its children on ([`Starter`]) and how it
//! reads a child's end ([`Death`]); what it asks and what it reads back are each
//! reader's own protocol.

#[cfg(not(unix))]
compile_error!("fvoci-confine holds a child with the process limits of Unix");

mod confinement;
mod death;
mod memory;
mod rlimit;
#[cfg(target_os = "linux")]
mod seccomp;
mod starter;
mod steps;

use std::fmt;
use std::io;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};

pub use confinement::Confinement;
pub use death::Death;
pub use memory::{MemoryBudget, MemoryReservation, MemorySource, Unreserved};
pub use starter::{Ended, Starter};
pub use steps::OOM_SCORE_ADJ;

/// The limits a child holds itself to, for the whole of its reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resources {
    /// Its address space (`RLIMIT_AS`, on Linux only), in bytes: an allocation past it
    /// fails, and aborts the child ([`Death::Aborted`]), not the server.
    pub address_space_bytes: NonZeroU64,
    /// Its CPU time (`RLIMIT_CPU`), in seconds ([`Death::CpuTime`]).
    pub cpu_seconds: NonZeroU32,
}

/// Which of the steps that close its authority a child takes: all of them, or (for the
/// probes of the readers' tests alone, to show what each step closes) all but the
/// filter, or none but the limits of its resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confine {
    /// Every step: what a reader's child takes.
    Fully,
    /// Every step but the filter of system calls.
    Unfiltered,
    /// The limits of its resources alone.
    ResourcesOnly,
}

/// A step of confinement that failed: the child does not read, and says why.
#[derive(Debug)]
pub struct Failure {
    what: &'static str,
    error: io::Error,
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.what, self.error)
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// A child's confinement, taken step by step in the order of the crate's list: begun
/// first thing in `main` ([`Steps::begin`]), the request's writer checked
/// ([`Steps::orphaned`]), the resources held before the file is read ([`Steps::hold`]),
/// and every door shut once it is read ([`Steps::shut`]). A step that fails is the
/// child's answer that it could not confine itself; it never reads then.
#[derive(Debug)]
pub struct Steps {
    confine: Confine,
    /// How steps 1 and 2 went: answered once the answer begins.
    early: io::Result<()>,
    /// The score the out-of-memory killer adds, as step 3 read it back (Linux's).
    oom_score_adj: Option<i32>,
}

impl Steps {
    /// Steps 1 and 2: closes every descriptor above 2 and has the kernel kill this
    /// process with its parent.
    ///
    /// A child calls it first in `main`, before a runtime, a configuration, a log or a
    /// file is opened: the descriptors it closes may have no owner in the process.
    #[must_use]
    pub fn begin(confine: Confine) -> Self {
        let early = if confine == Confine::ResourcesOnly {
            Ok(())
        } else {
            steps::close_inherited().and_then(|()| steps::die_with_parent())
        };
        Self {
            confine,
            early,
            oom_score_adj: None,
        }
    }

    /// Whether the process `parent`, which wrote the request, is no longer this one's
    /// parent: it ended before the death signal was set, and this process was handed to
    /// another (init, or a subreaper) and would outlive it. The child ends then.
    #[must_use]
    pub fn orphaned(&self, parent: u32) -> bool {
        self.confine != Confine::ResourcesOnly && !steps::is_parent(parent)
    }

    /// Step 3: how steps 1 and 2 went, then (on Linux) the score of the out-of-memory
    /// killer raised to [`OOM_SCORE_ADJ`] and read back, so that a host or a cgroup out
    /// of memory kills a reader's child before the server; then the limits of
    /// `resources` (the address space on Linux alone), no core file, no file written,
    /// few open files, and no new process or thread.
    ///
    /// # Errors
    ///
    /// The step that failed: a score that cannot be raised is one, as a limit is.
    pub fn hold(&mut self, resources: &Resources) -> Result<(), Failure> {
        if let Err(error) = &self.early {
            return Err(Failure {
                what: "confining the reader failed",
                error: io::Error::new(error.kind(), error.to_string()),
            });
        }
        self.oom_score_adj = steps::first_to_be_killed().map_err(|error| Failure {
            what: "raising the score of the out-of-memory killer failed",
            error,
        })?;
        rlimit::hold(resources).map_err(|error| Failure {
            what: "setting the limits failed",
            error,
        })?;
        if self.confine == Confine::ResourcesOnly {
            return Ok(());
        }
        rlimit::no_new_processes().map_err(confining)
    }

    /// Steps 4 and 5, once the file is read: no new privileges and Landlock (where the
    /// kernel has it), then the filter of system calls, for good; what confines the
    /// child then: the ABI of Landlock's that holds and the score step 3 set.
    ///
    /// # Errors
    ///
    /// The step that failed: on Linux a kernel that refuses either, or a host with no
    /// filter written for its architecture. A kernel without Landlock is no failure.
    pub fn shut(&self) -> Result<Confinement, Failure> {
        if self.confine == Confine::ResourcesOnly {
            return Ok(Confinement::held(None, self.oom_score_adj));
        }
        let landlock_abi = steps::shut_out().map_err(confining)?;
        if self.confine == Confine::Fully {
            steps::filter().map_err(confining)?;
        }
        Ok(Confinement::held(landlock_abi, self.oom_score_adj))
    }
}

/// A failure to confine the reader.
fn confining(error: io::Error) -> Failure {
    Failure {
        what: "confining the reader failed",
        error,
    }
}

/// The executable this process runs, to start as a child: on Linux the file the server
/// was started from even if another was put at its path since (an upgrade while it
/// runs; a child's protocol carries a version in its magic), elsewhere the file at the
/// path the process was started from.
///
/// # Errors
///
/// Returns why the path of the running executable is not known.
pub fn this_executable() -> io::Result<PathBuf> {
    let running = Path::new("/proc/self/exe");
    if cfg!(target_os = "linux") && running.exists() {
        return Ok(running.to_owned());
    }
    std::env::current_exe()
}
