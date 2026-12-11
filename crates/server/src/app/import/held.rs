//! What the readers of an import hold before it is staged, counted as it is read. An
//! upload is bounded in bytes, but what is read from it can be many times them: a block
//! for each line of an outline, a part for each file a note lists, a card for each note
//! of a deck. So a reader takes what it is about to hold from one [`Held`], and stops
//! once that is spent: the readers of notes refuse the import ([`Spent`] as an
//! [`AppError`]), those of decks and bookmarks leave out the rest and say so.

use crate::error::{AppError, Reason};

/// How many more bytes the readers of an import may hold.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Held {
    left: usize,
    most: usize,
}

/// Bytes [`Held::take`] refused: they would hold more than its most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spent {
    most: usize,
}

impl Held {
    /// What may hold `most` bytes, none held yet.
    pub(crate) const fn new(most: usize) -> Self {
        Self { left: most, most }
    }

    /// Takes `bytes`, about to be held.
    ///
    /// # Errors
    ///
    /// [`Spent`] where they would hold more than the most; nothing is left to take then.
    pub(crate) const fn take(&mut self, bytes: usize) -> Result<(), Spent> {
        if let Some(left) = self.left.checked_sub(bytes) {
            self.left = left;
            return Ok(());
        }
        self.left = 0;
        Err(Spent { most: self.most })
    }

    /// Counts `bytes` held already, whether there was room or not: once they reach the
    /// most, it is spent.
    pub(crate) const fn count(&mut self, bytes: usize) {
        self.left = self.left.saturating_sub(bytes);
    }

    /// Whether nothing more may be held.
    pub(crate) const fn is_spent(&self) -> bool {
        self.left == 0
    }

    /// The bytes held, as far as the most.
    #[cfg(test)]
    pub(crate) const fn held(&self) -> usize {
        self.most - self.left
    }

    /// Gives back `bytes` no longer held.
    pub(crate) fn give_back(&mut self, bytes: usize) {
        self.left = self.left.saturating_add(bytes).min(self.most);
    }
}

impl From<Spent> for AppError {
    /// 413 `archive_too_large`: the export is read into more than an import may hold.
    fn from(spent: Spent) -> Self {
        let mib = spent.most.div_ceil(1024 * 1024);
        Self::too_large(
            format_args!("the export is read into more than the {mib} MiB an import may hold"),
            u64::try_from(spent.most).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::ArchiveTooLarge)
    }
}
