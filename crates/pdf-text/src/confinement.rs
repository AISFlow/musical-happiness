//! What confines the reader's child on this host, for the server to say when it starts.

use std::io;

/// What the child's confinement closes on this host, and what it leaves open.
///
/// The child confines itself the same way on every host; what holds depends on the
/// kernel (Landlock, the filter of system calls) and on who runs the server (root is
/// exempt from the limit of processes). A few rows are open on every host and are not
/// listed here: the child may `stat` a path it names, as Landlock leaves the metadata
/// of files to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confinement {
    linux: bool,
    landlock_abi: Option<u8>,
    filter_loads: bool,
    root: bool,
}

impl Confinement {
    /// Finds out on a thread of its own, which then ends: it takes the child's steps
    /// that depend on the kernel (no new privileges, Landlock, the filter of system
    /// calls) as the child does, and sees what held. The calling thread and the rest of
    /// the process are not confined.
    ///
    /// The steps before them (closing descriptors, the death signal, the limits) cannot
    /// be tried on a thread of the server without touching the server: if the host
    /// refuses one of them (a container's own filter refusing `close_range`, say), the
    /// first PDF says so as [`crate::ExtractError::Unavailable`].
    ///
    /// # Errors
    ///
    /// Fails if the thread cannot be started, or if it panicked.
    pub fn of_this_host() -> io::Result<Self> {
        let root = rustix::process::getuid().is_root();
        let (linux, landlock_abi, filter_loads) = std::thread::Builder::new()
            .name("pdf-text-confinement".to_owned())
            .spawn(confine_this_thread)?
            .join()
            .map_err(|_panicked| io::Error::other("the thread that confined itself panicked"))?;
        Ok(Self {
            linux,
            landlock_abi,
            filter_loads,
            root,
        })
    }

    /// The ABI of Landlock's that holds the child, if the kernel has Landlock.
    #[must_use]
    pub fn landlock_abi(&self) -> Option<u8> {
        self.landlock_abi
    }

    /// Whether the child reads PDFs: on Linux, only if it can load its filter of system
    /// calls; it refuses every PDF otherwise ([`crate::ExtractError::Unavailable`]).
    #[must_use]
    pub fn reads(&self) -> bool {
        !self.linux || self.filter_loads
    }

    /// What this host leaves open to the child that a Linux host with Landlock, and a
    /// server not run as root, close.
    #[must_use]
    pub fn open(&self) -> Vec<&'static str> {
        let mut open = Vec::new();
        if !self.linux {
            open.push(
                "files, the network and other processes: off Linux only the limits of \
                 resources hold the child",
            );
            return open;
        }
        if self.landlock_abi.is_none() {
            open.push(
                "the files its user may read, write or run, the server's environment in \
                 /proc among them: the kernel has no Landlock",
            );
        }
        if self.root {
            open.push(
                "new processes and threads: the server runs as root, which the limit of \
                 processes exempts",
            );
        }
        open
    }
}

/// Takes the child's steps that depend on the kernel on this thread: whether this is
/// Linux, the ABI of Landlock's that held, and whether the filter loaded.
#[cfg(target_os = "linux")]
fn confine_this_thread() -> (bool, Option<u8>, bool) {
    if rustix::thread::set_no_new_privs(true).is_err() {
        return (true, None, false);
    }
    let landlock_abi = crate::child::confine::landlock()
        .ok()
        .and_then(|status| enforced_abi(&status));
    let filter_loads = crate::child::confine::seccomp::load().is_ok();
    (true, landlock_abi, filter_loads)
}

/// Nothing depends on the kernel off Linux.
#[cfg(not(target_os = "linux"))]
fn confine_this_thread() -> (bool, Option<u8>, bool) {
    (false, None, false)
}

/// The ABI of Landlock's that `status` says holds, if it holds at all.
#[cfg(target_os = "linux")]
fn enforced_abi(status: &landlock::RestrictionStatus) -> Option<u8> {
    use landlock::{ABI, LandlockStatus, RulesetStatus};
    if status.ruleset == RulesetStatus::NotEnforced {
        return None;
    }
    let LandlockStatus::Available { effective_abi, .. } = status.landlock else {
        return None;
    };
    match effective_abi {
        ABI::V1 => Some(1),
        ABI::V2 => Some(2),
        ABI::V3 => Some(3),
        ABI::V4 => Some(4),
        ABI::V5 => Some(5),
        ABI::V6 => Some(6),
        ABI::V7 => Some(7),
        ABI::V8 => Some(8),
        ABI::V9 => Some(9),
        ABI::V10 => Some(10),
        ABI::Unsupported => None,
        // A newer ABI than this list names: the crate was raised without it.
        _ => Some(11),
    }
}
