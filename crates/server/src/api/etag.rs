//! The validators of answers a client keeps and asks about again (RFC 9110 §8.8.3):
//! strong entity tags made from what the answer is of, and `If-None-Match` compared
//! with them (§13.1.2).

use axum::http::HeaderMap;
use axum::http::header::IF_NONE_MATCH;
use sha2::{Digest as _, Sha256};

/// A strong quoted entity tag: the SHA-256 digest of `parts` in lowercase hexadecimal.
/// Each part is taken with its length, so that no two lists of parts make one tag
/// by running together (`["ab", "c"]` and `["a", "bc"]` differ).
pub(super) fn strong(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part);
    }
    quoted(&hasher.finalize())
}

/// A strong entity tag of `digest`: its bytes in lowercase hexadecimal, quoted.
pub(super) fn quoted(digest: &[u8]) -> String {
    let mut tag = String::with_capacity(2 + digest.len() * 2);
    tag.push('"');
    for byte in digest {
        tag.push(lower_hex_digit(byte >> 4));
        tag.push(lower_hex_digit(byte & 0x0f));
    }
    tag.push('"');
    tag
}

/// The lower-case hexadecimal digit of a nibble.
fn lower_hex_digit(nibble: u8) -> char {
    char::from_digit(u32::from(nibble), 16).unwrap_or('0')
}

/// Whether the request's `If-None-Match` names `current_etag` (or is `*`), compared
/// weakly as RFC 9110 §13.1.2 asks: a `W/` before a tag is not looked at.
pub(super) fn if_none_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            let trimmed = value.trim();
            if trimmed == "*" {
                return true;
            }
            trimmed.split(',').any(|part| {
                let candidate = part.trim();
                let opaque = candidate.strip_prefix("W/").unwrap_or(candidate);
                opaque == current_etag
            })
        })
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn a_tag_is_quoted_lowercase_hex_and_keeps_its_parts_apart() {
        let tag = strong(&[b"ab", b"c"]);
        assert_eq!(tag.len(), 66);
        assert!(tag.starts_with('"') && tag.ends_with('"'));
        assert!(
            tag[1..65]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_ne!(tag, strong(&[b"a", b"bc"]));
        assert_eq!(tag, strong(&[b"ab", b"c"]));
    }

    #[test]
    fn if_none_match_is_compared_weakly_in_a_list_or_as_any() {
        let tag = strong(&[b"x"]);
        let asked = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(IF_NONE_MATCH, HeaderValue::from_str(value).unwrap());
            if_none_match_matches(&headers, &tag)
        };
        assert!(asked(&tag));
        assert!(asked(&format!("W/{tag}")));
        assert!(asked(&format!("\"other\", {tag}")));
        assert!(asked("*"));
        assert!(!asked("\"other\""));
        assert!(!if_none_match_matches(&HeaderMap::new(), &tag));
    }
}
