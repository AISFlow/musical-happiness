//! Why an extraction has no text: the PDF's fault, a limit, or the child's.

use std::fmt;
use std::io;
use std::num::{NonZeroU64, NonZeroUsize};
use std::time::Duration;

use thiserror::Error;

/// Why [`crate::Extractor::extract`] gave no text.
#[derive(Debug, Error)]
pub enum ExtractError {
    /// The PDF is encrypted with a password other than the empty one.
    #[error("the PDF is encrypted with a password")]
    Encrypted,
    /// The reader could not open the PDF: not a PDF, truncated past repair, or a
    /// structure it does not read. The detail is the reader's, cut short, for a log.
    #[error("the PDF could not be read: {0}")]
    Malformed(String),
    /// The PDF is larger than [`crate::Limits::input_bytes`]; no child was started.
    #[error("the PDF has {bytes} bytes, over the limit of {limit}")]
    TooLarge {
        /// How large the PDF is.
        bytes: u64,
        /// The limit it is over.
        limit: NonZeroU64,
    },
    /// The child did not answer within [`crate::Limits::wall_time`] and was killed.
    #[error("the reader did not answer within {0:?} and was killed")]
    TimedOut(Duration),
    /// The child ended before it answered.
    #[error("the reader ended before it answered: {0}")]
    Killed(Death),
    /// Every page was read, to the end of the document, and none has text: a scan, or
    /// pages of figures alone. There is no OCR. A reading that a limit or an unreadable
    /// page stopped short is an [`crate::Extraction`] that says so, even if empty.
    #[error("the PDF has no text layer")]
    NoTextLayer,
    /// No child could be started, or it could not hold itself to its limits: a fault of
    /// the machine or its configuration, not of the PDF.
    #[error("the reader could not be started: {0}")]
    Unavailable(#[source] io::Error),
    /// The child wrote what the protocol does not allow; it was killed.
    #[error("the reader broke the protocol: {0}")]
    Protocol(ProtocolError),
    /// Every child of the [`crate::Extractor`] was reading, and the call could not wait
    /// for one: too many were waiting, or none ended within the wall time. No child was
    /// started; the PDF may be read later.
    #[error("the reader is busy: {max_children} children are reading")]
    Busy {
        /// The most children of the extractor at once.
        max_children: NonZeroUsize,
    },
}

impl ExtractError {
    /// A short name of the cause that does not change with the wording: what Wave 25B
    /// stores as the reason a file has no pages.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::Malformed(_) => "malformed",
            Self::TooLarge { .. } => "too_large",
            Self::TimedOut(_) => "timed_out",
            Self::Killed(_) => "killed",
            Self::NoTextLayer => "no_text_layer",
            Self::Unavailable(_) => "unavailable",
            Self::Protocol(_) => "protocol",
            Self::Busy { .. } => "busy",
        }
    }
}

/// How a child ended without an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Death {
    /// It used up its CPU time (`SIGXCPU`, [`crate::Limits::cpu_seconds`]).
    CpuTime,
    /// It aborted: an allocation failed under [`crate::Limits::address_space_bytes`],
    /// or its stack overflowed on a deeply nested input (`SIGABRT`, `SIGSEGV`,
    /// `SIGBUS`).
    Aborted,
    /// The reader panicked (the exit code of a panic, 101).
    Panicked,
    /// It made a system call its filter does not let through (`SIGSYS`): a reader taken
    /// over by its PDF, or a call the reader needs that the filter's list misses (a new
    /// version of the reader or of the C library), which is this crate's to fix.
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

    /// How a child that `signal` ended died.
    pub(crate) fn of_signal(signal: i32) -> Self {
        match signal {
            libc::SIGXCPU => Self::CpuTime,
            libc::SIGABRT | libc::SIGSEGV | libc::SIGBUS => Self::Aborted,
            libc::SIGSYS => Self::ForbiddenCall,
            other => Self::Signal(other),
        }
    }

    /// How a child that exited with `code` and no answer died.
    pub(crate) fn of_code(code: i32) -> Self {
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

/// How a child broke the protocol.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    /// It wrote more than an answer within the limits can hold.
    #[error("it wrote more than {bound} bytes")]
    TooLong {
        /// The most bytes an answer within the limits takes.
        bound: u64,
    },
    /// What it wrote is not an answer: the reason says where it went wrong.
    #[error("its answer is garbled: {0}")]
    Garbled(&'static str),
}
