//! What one extraction is held to: each limit with its default and the reason for it.
//!
//! The defaults were measured on the server's release build (Wave 25B-1): a textbook
//! of 1,185 pages and 39.5 MB, a paper of 27 pages and 42.9 MB, a report of 214 pages,
//! and Korean documents made from slides, word processors and TeX.

use std::num::{NonZeroU32, NonZeroU64};
use std::time::Duration;

/// A mebibyte.
const MIB: u64 = 1024 * 1024;

/// The limits of one extraction. No limit can be zero; [`Limits::default`] gives the
/// measured defaults, and a caller changes a field with struct update syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest PDF read, in bytes. A larger one is refused before a child starts
    /// ([`crate::ExtractError::TooLarge`]). Default 128 MiB: a paper of 50 MB whose
    /// figures are scans fits with room; the parent holds the bytes once and the child
    /// twice (the reader copies them).
    pub input_bytes: NonZeroU64,
    /// The most pages read; the rest are left ([`crate::Truncation::Pages`]). Default
    /// 2,000: the textbook of 1,185 pages fits, and 2,000 pages take about 15 s.
    pub pages: NonZeroU32,
    /// The most text of one page, in bytes of UTF-8 in NFC; the rest of that page is
    /// left ([`crate::Truncation::PageText`]). Default 256 KiB: a dense page of a paper
    /// holds 5 to 20 KB, and a page of small-print tables or of CJK some 50 KB.
    pub page_text_bytes: NonZeroU32,
    /// The most text of the whole document; reading stops there
    /// ([`crate::Truncation::TotalText`]). Default 16 MiB: 2,000 pages of 8 KB, where
    /// the textbook of 1,185 pages has 2.4 MB. It also bounds what the parent buffers.
    pub total_text_bytes: NonZeroU64,
    /// How long the parent waits for the whole answer before it kills the child
    /// ([`crate::ExtractError::TimedOut`]); a zero time ends it at once. Default 60 s:
    /// twice the CPU time, so that a busy machine does not kill honest work, and it
    /// ends a child that waits on nothing.
    pub wall_time: Duration,
    /// The child's address space (`RLIMIT_AS`, Linux only), in bytes. Default 1 GiB:
    /// four times the 263 MB peak of the textbook; an allocation past it aborts the
    /// child ([`crate::Death::Aborted`]), not the server.
    pub address_space_bytes: NonZeroU64,
    /// The child's CPU time (`RLIMIT_CPU`), in seconds. Default 30 s: four times the
    /// 7 s the textbook of 1,185 pages took.
    pub cpu_seconds: NonZeroU32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: NonZeroU64::new(128 * MIB).expect("128 MiB is not zero"),
            pages: NonZeroU32::new(2_000).expect("2,000 is not zero"),
            page_text_bytes: NonZeroU32::new(256 * 1024).expect("256 KiB is not zero"),
            total_text_bytes: NonZeroU64::new(16 * MIB).expect("16 MiB is not zero"),
            wall_time: Duration::from_secs(60),
            address_space_bytes: NonZeroU64::new(1024 * MIB).expect("1 GiB is not zero"),
            cpu_seconds: NonZeroU32::new(30).expect("30 is not zero"),
        }
    }
}
