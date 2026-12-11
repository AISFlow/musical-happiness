//! How a child ended without an answer, from its exit status.

use std::fmt;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

/// How a child ended without an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Death {
    /// It used up its CPU time (`SIGXCPU`, [`crate::Resources::cpu_seconds`]).
    CpuTime,
    /// It aborted: an allocation failed under [`crate::Resources::address_space_bytes`],
    /// or its stack overflowed on a deeply nested input (`SIGABRT`, `SIGSEGV`,
    /// `SIGBUS`).
    Aborted,
    /// The reader panicked (the exit code of a panic, 101).
    Panicked,
    /// It made a system call its filter does not let through (`SIGSYS`): a reader taken
    /// over by its file, or a call the reader needs that the filter's list misses (a new
    /// version of the reader or of the C library), which this crate is to fix.
    ForbiddenCall,
    /// Another signal ended it: `SIGKILL` from the kernel's out-of-memory killer, from
    /// the kernel because the server ended, or from somebody else.
    Signal(i32),
    /// It exited with this code and no answer.
    Exit(i32),
}

impl Death {
    /// The exit code of a Rust program that panicked.
    const PANIC_CODE: i32 = 101;

    /// How a child that ended with `status` died: `None` if it exited with 0, and
    /// `Err` with the status if it says neither a code nor a signal.
    ///
    /// # Errors
    ///
    /// The status, when it has neither a code nor a signal.
    pub fn of_status(status: ExitStatus) -> Result<Option<Self>, ExitStatus> {
        match (status.code(), status.signal()) {
            (Some(0), _) => Ok(None),
            (Some(code), _) => Ok(Some(Self::of_code(code))),
            (None, Some(signal)) => Ok(Some(Self::of_signal(signal))),
            (None, None) => Err(status),
        }
    }

    /// How a child that `signal` ended died.
    #[must_use]
    pub fn of_signal(signal: i32) -> Self {
        match signal {
            libc::SIGXCPU => Self::CpuTime,
            libc::SIGABRT | libc::SIGSEGV | libc::SIGBUS => Self::Aborted,
            libc::SIGSYS => Self::ForbiddenCall,
            other => Self::Signal(other),
        }
    }

    /// How a child that exited with `code` and no answer died.
    #[must_use]
    pub fn of_code(code: i32) -> Self {
        if code == Self::PANIC_CODE {
            Self::Panicked
        } else {
            Self::Exit(code)
        }
    }
}

impl fmt::Display for Death {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CpuTime => formatter.write_str("it used up its CPU time"),
            Self::Aborted => formatter.write_str("it aborted (out of memory or stack)"),
            Self::Panicked => formatter.write_str("it panicked"),
            Self::ForbiddenCall => formatter.write_str("it made a system call it may not"),
            Self::Signal(signal) => write!(formatter, "signal {signal}"),
            Self::Exit(code) => write!(formatter, "it exited with {code}"),
        }
    }
}
