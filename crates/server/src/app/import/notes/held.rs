//! What the readers of an export hold before its pages are staged, counted as it is read.
//! An export is bounded in bytes, but what is read from it can be many times them: a block
//! for each line of an outline, a part for each file a note lists. So every reader takes
//! what it is about to hold from one [`Held`] of the export, and the import is refused once
//! that is spent, before more is held.

use crate::error::{AppError, Reason};

/// The most bytes the readers of one export hold at once: the Markdown of its notes, and
/// the outlines of an outliner's pages with each block's own size. The bodies of an import
/// hold a million nodes at most: this is room for that many of a few hundred bytes each.
pub(super) const MOST_HELD_BYTES: usize = 256 * 1024 * 1024;

/// How many more bytes the readers of an export may hold.
#[derive(Debug, Clone, Copy)]
pub(super) struct Held {
    left: usize,
    most: usize,
}

impl Default for Held {
    fn default() -> Self {
        Self::new(MOST_HELD_BYTES)
    }
}

impl Held {
    /// What may hold `most` bytes, none held yet.
    pub(super) const fn new(most: usize) -> Self {
        Self { left: most, most }
    }

    /// Takes `bytes`, about to be held.
    ///
    /// # Errors
    ///
    /// 413 where they would hold more than the export may; nothing is left to take then.
    pub(super) fn take(&mut self, bytes: usize) -> Result<(), AppError> {
        if let Some(left) = self.left.checked_sub(bytes) {
            self.left = left;
            return Ok(());
        }
        self.left = 0;
        let most = self.most;
        let mib = most.div_ceil(1024 * 1024);
        Err(AppError::too_large(
            format_args!("the export is read into more than the {mib} MiB an import may hold"),
            u64::try_from(most).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::ArchiveTooLarge))
    }

    /// Gives back `bytes` no longer held.
    pub(super) fn give_back(&mut self, bytes: usize) {
        self.left = self.left.saturating_add(bytes).min(self.most);
    }
}
