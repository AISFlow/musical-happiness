//! How much text a tool that answers with many texts gives in all.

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
}
