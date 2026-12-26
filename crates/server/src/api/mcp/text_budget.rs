//! How much text a tool that answers with many texts gives in all.

use std::mem;

use super::reads::{MAX_FILE_TEXT_BYTES, truncate_utf8_bytes};

/// What is left of the 32 KiB of text one answer holds, given in the order asked: a
/// text past it is cut between two characters, and those after it are empty.
#[derive(Debug)]
pub(super) struct TextBudget {
    left: usize,
}

impl TextBudget {
    /// All of it.
    pub(super) fn new() -> Self {
        Self {
            left: MAX_FILE_TEXT_BYTES,
        }
    }

    /// Cuts `text` to what is left and takes that off it; whether anything was cut.
    pub(super) fn cut(&mut self, text: &mut String) -> bool {
        let (kept, truncated) = truncate_utf8_bytes(text, self.left);
        let kept = kept.len();
        text.truncate(kept);
        self.left -= kept;
        truncated
    }

    /// Takes `bytes` of text that is given whole or not at all; whether there was room.
    pub(super) fn takes(&mut self, bytes: usize) -> bool {
        let Some(left) = self.left.checked_sub(bytes) else {
            return false;
        };
        self.left = left;
        true
    }

    /// Takes `bytes` of what is left, or all of it, apart for texts of their own.
    pub(super) fn set_aside(&mut self, bytes: usize) -> Self {
        let left = bytes.min(self.left);
        self.left -= left;
        Self { left }
    }

    /// Takes back what is left of `apart`, which has nothing after it.
    pub(super) fn take_back(&mut self, apart: &mut Self) {
        self.left += mem::take(&mut apart.left);
    }

    /// Whether nothing is left, so that a text need not be made to be cut.
    pub(super) fn is_spent(&self) -> bool {
        self.left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_cut_between_characters_once_the_budget_is_spent() {
        let mut budget = TextBudget::new();
        let mut first = "a".repeat(MAX_FILE_TEXT_BYTES - 4);
        assert!(!budget.cut(&mut first));
        assert!(!budget.is_spent());
        let mut second = "가나다".to_owned();
        assert!(budget.cut(&mut second));
        assert_eq!(second, "가", "three of the four bytes left");
        let mut third = "b".to_owned();
        assert!(!budget.cut(&mut third));
        assert!(budget.is_spent());
        let mut fourth = "c".to_owned();
        assert!(budget.cut(&mut fourth));
        assert_eq!(fourth, "");
        assert!(!budget.cut(&mut String::new()), "nothing is cut of nothing");
    }

    #[test]
    fn what_is_set_aside_is_taken_whole_and_the_rest_of_it_goes_back() {
        let mut budget = TextBudget::new();
        let mut apart = budget.set_aside(10);
        assert!(!budget.takes(MAX_FILE_TEXT_BYTES - 9), "ten are apart");
        assert!(budget.takes(MAX_FILE_TEXT_BYTES - 10));
        assert!(apart.takes(7));
        assert!(!apart.takes(4), "three are left");
        budget.take_back(&mut apart);
        assert!(apart.is_spent());
        assert!(budget.takes(3), "what was not used");
        assert!(budget.is_spent());
        assert!(budget.set_aside(10).is_spent(), "no more than there is");
    }
}
