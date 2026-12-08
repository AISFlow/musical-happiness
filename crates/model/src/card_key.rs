//! Project unique card IDs (`PREFIX-123`) and prefix validation.

/// Minimum length of a board card ID prefix (`2` characters, e.g. `AB`).
pub const CARD_ID_PREFIX_MIN_LEN: usize = 2;

/// Maximum length of a board card ID prefix (`8` characters, e.g. `PLATFORM`).
pub const CARD_ID_PREFIX_MAX_LEN: usize = 8;

/// Returns whether `prefix` matches `^[A-Z][A-Z0-9]{1,7}$`.
#[must_use]
pub fn is_valid_card_id_prefix(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    (CARD_ID_PREFIX_MIN_LEN..=CARD_ID_PREFIX_MAX_LEN).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// Formats a card's project key (`PREFIX-42`) when both board prefix and card number exist.
#[must_use]
pub fn format_card_key(prefix: Option<&str>, number: Option<u32>) -> Option<String> {
    let prefix = prefix.filter(|text| is_valid_card_id_prefix(text))?;
    let number = number.filter(|value| *value > 0)?;
    Some(format!("{prefix}-{number}"))
}

/// Parses a card key with an optional leading `#` (e.g. `#LAB-42`, `lab-42`, `#DEV-0007`)
/// into `(UPPERCASE_PREFIX, positive_number)`.
#[must_use]
pub fn parse_card_key(text: &str) -> Option<(String, u32)> {
    let trimmed = text.trim();
    let body = trimmed.strip_prefix('#').unwrap_or(trimmed);
    parse_card_key_body(body)
}

/// Parses a `#`-prefixed card key (`#LAB-42`, `#lab-042`) into `(UPPERCASE_PREFIX, number)`.
#[must_use]
pub fn parse_hash_card_key(text: &str) -> Option<(String, u32)> {
    let body = text.trim().strip_prefix('#')?;
    parse_card_key_body(body)
}

fn parse_card_key_body(body: &str) -> Option<(String, u32)> {
    let (raw_prefix, raw_digits) = body.split_once('-')?;
    if raw_digits.is_empty() || !raw_digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let prefix = raw_prefix.to_ascii_uppercase();
    if !is_valid_card_id_prefix(&prefix) {
        return None;
    }
    let number = raw_digits
        .parse::<i32>()
        .ok()
        .filter(|value| *value > 0)
        .and_then(|value| u32::try_from(value).ok())?;
    Some((prefix, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_validation_enforces_uppercase_alphanumeric_bounds() {
        for valid in ["AB", "LAB", "DEV", "PROJ2", "A1B2C3D4"] {
            assert!(is_valid_card_id_prefix(valid), "{valid:?}");
        }
        for invalid in [
            "",
            "A",
            "1AB",
            "lab",
            "Lab",
            "LAB-1",
            "LAB_1",
            "ABCDEFGHI",
            "가나",
        ] {
            assert!(!is_valid_card_id_prefix(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn card_key_formatting_and_parsing_round_trip() {
        assert_eq!(
            format_card_key(Some("LAB"), Some(42)),
            Some("LAB-42".to_owned())
        );
        assert_eq!(format_card_key(None, Some(42)), None);
        assert_eq!(format_card_key(Some("LAB"), None), None);
        assert_eq!(format_card_key(Some("LAB"), Some(0)), None);

        assert_eq!(parse_card_key("#LAB-42"), Some(("LAB".to_owned(), 42)));
        assert_eq!(parse_card_key("  lab-0042  "), Some(("LAB".to_owned(), 42)));
        assert_eq!(
            parse_hash_card_key("#DEV-108"),
            Some(("DEV".to_owned(), 108))
        );
        assert_eq!(parse_hash_card_key("DEV-108"), None);
        for bad in [
            "",
            "#42",
            "LAB-0",
            "LAB--1",
            "A-1",
            "LAB-1a",
            "#LAB-2147483648",
        ] {
            assert_eq!(parse_card_key(bad), None, "{bad:?}");
        }
    }
}
