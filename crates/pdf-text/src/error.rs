//! Why an extraction has no text: the PDF's fault, a limit, or the child's.

use std::io;
use std::num::{NonZeroU64, NonZeroUsize};
use std::time::Duration;

use fvoci_confine::Death;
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
    /// for one: too many were waiting, or none ended within the wall time; or the memory
    /// the readers' children may take together had no room for one within it. No child
    /// was started; the PDF may be read later.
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
