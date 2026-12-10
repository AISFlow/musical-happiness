//! What a search asks of the database besides its words: a card's number (`#12`), and
//! which containers of a workspace it reaches.

/// If `text` is a card-number query (`#12`, or `#00012` normalized to `12`), returns that
/// positive card number. Returns `None` if it does not start with `#`, contains any
/// non-ASCII-digit after `#`, is zero, or exceeds `i32::MAX` (matching OpenAPI `int32`).
pub(crate) fn card_number_query(text: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix('#')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits
        .parse::<i32>()
        .ok()
        .filter(|number| *number > 0)
        .and_then(|number| u32::try_from(number).ok())
}

/// Which containers of a workspace a search reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Containers<'a> {
    /// These: the ones the user reads.
    Listed(&'a [String]),
    /// All of the workspace: for a user who reads more containers than a statement
    /// binds. What comes back is checked one by one all the same.
    All,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_number_query_normalizes_hash_digits_and_leaves_other_queries_as_text() {
        assert_eq!(card_number_query("#12"), Some(12));
        assert_eq!(card_number_query("  #0012  "), Some(12));
        assert_eq!(card_number_query("#01"), Some(1));
        assert_eq!(card_number_query("#2147483647"), Some(2_147_483_647));
        for other in [
            "",
            "#",
            "#0",
            "#000",
            "12",
            "#12a",
            "#12 plan",
            "plan #12",
            "#+12",
            "#-12",
            "##12",
            "# 12",
            "#2147483648",
            "#999999999999",
            "#١٢",
        ] {
            assert_eq!(card_number_query(other), None, "{other:?}");
        }
    }
}
