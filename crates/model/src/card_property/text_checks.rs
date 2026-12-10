//! Text-value syntax validators for `number`, `email`, and `url` card properties.

pub(super) fn is_number_entry(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let trimmed = text.trim_start();
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    digits.bytes().next().is_some_and(|b| b.is_ascii_digit())
}

pub(crate) fn is_email_entry(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let Some((local, host)) = text.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || host.contains('@')
        || local.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '@' | '<' | '>' | '(' | ')' | '[' | ']' | '\\' | ',' | ';' | ':' | '"'
                )
        })
    {
        return false;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let (tld, labels) = parts.split_last().expect("at least 2 parts");
    labels
        .iter()
        .all(|label| !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && tld.chars().count() >= 2
        && tld.chars().all(char::is_alphabetic)
}

pub(super) fn is_url_entry(text: &str) -> bool {
    let address = text.trim();
    address.is_empty()
        || (!address.chars().any(char::is_whitespace) && address.chars().any(char::is_alphanumeric))
}
