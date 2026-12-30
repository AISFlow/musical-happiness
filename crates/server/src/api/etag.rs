//! The validators of answers a client keeps and asks about again (RFC 9110 §8.8.3):
//! strong entity tags made from what the answer is of, and `If-Match` and
//! `If-None-Match` compared with them (§13.1.1, §13.1.2).

use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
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
    format!("\"{}\"", fvoci_model::lower_hex(digest))
}

/// How two entity tags are compared (RFC 9110 §8.8.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    /// A tag marked weak (`W/`) is the same as none, not even as itself.
    Strong,
    /// A `W/` before a tag is not looked at.
    Weak,
}

/// Whether the request's `If-Match` names `current_etag`, a strong one (or is `*`),
/// compared strongly as RFC 9110 §13.1.1 asks. Not so for a request without the header:
/// whether that is let through is the caller's to say.
pub(super) fn if_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    any_names(headers, &IF_MATCH, current_etag, Comparison::Strong)
}

/// Whether the request's `If-None-Match` names `current_etag` (or is `*`), compared
/// weakly as RFC 9110 §13.1.2 asks.
pub(super) fn if_none_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    any_names(headers, &IF_NONE_MATCH, current_etag, Comparison::Weak)
}

/// Whether the request's field `name` names `tag`, or is `*`. The lines of a field sent in
/// several are one list, as if a comma parted them (RFC 9110 §5.3): a `*` beside a tag is
/// then no `*` of its own.
fn any_names(headers: &HeaderMap, name: &HeaderName, tag: &str, comparison: Comparison) -> bool {
    let lines: Vec<&[u8]> = headers
        .get_all(name)
        .iter()
        .map(HeaderValue::as_bytes)
        .collect();
    !lines.is_empty() && names(&lines.join(b", ".as_slice()), tag.as_bytes(), comparison)
}

/// Whether the field value `list` is `*` and nothing else, or a list of entity tags one of
/// which is `tag` by `comparison`. It is read as bytes, tag by tag: a tag's quotes hold any
/// byte but a quote (RFC 9110 §8.8.3: `obs-text`, and commas, included). What has no quote
/// where a tag begins is passed over to the next comma. A list where anything but space
/// comes between a closing quote and the next comma names nothing: where its tags begin
/// and end is a guess.
fn names(list: &[u8], tag: &[u8], comparison: Comparison) -> bool {
    if list.trim_ascii() == b"*" {
        return true;
    }
    let mut rest = list;
    let mut is_named = false;
    loop {
        let element = rest.trim_ascii_start();
        let weak = element.strip_prefix(b"W/");
        let opaque = weak.unwrap_or(element);
        let comparable = weak.is_none() || comparison == Comparison::Weak;
        let closing = opaque
            .strip_prefix(b"\"")
            .and_then(|inside| inside.iter().position(|&byte| byte == b'"'));
        // A quoted tag runs to its closing quote, over any comma it holds.
        let (quoted, after) = opaque.split_at(closing.map_or(0, |at| at + 2));
        let comma = after.iter().position(|&byte| byte == b',');
        let between = &after[..comma.unwrap_or(after.len())];
        if closing.is_some() && !between.trim_ascii().is_empty() {
            return false;
        }
        is_named |= comparable && quoted == tag;
        match comma {
            Some(comma) => rest = &after[comma + 1..],
            None => return is_named,
        }
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn if_none_match_is_read_as_bytes_tag_by_tag() {
        let tag = strong(&[b"x"]);
        let asked = |value: &[u8]| {
            let mut headers = HeaderMap::new();
            headers.insert(IF_NONE_MATCH, HeaderValue::from_bytes(value).unwrap());
            if_none_match_matches(&headers, &tag)
        };
        let after = |first: &[u8]| [first, b", ", tag.as_bytes()].concat();
        // `obs-text` in another tag, which is no `str`.
        assert!(asked(&after(b"\"\x80\"")));
        assert!(asked(&after(b"W/\"caf\xc3\xa9\xff\"")));
        // A comma inside another tag's quotes; elements that are empty or no tag.
        assert!(asked(&after(b"\"a,b\"")));
        assert!(asked(&after(b", ,junk")));
        assert!(!asked(b"\"\x80\""));
        let quoted_inside = [b"\"x, ".as_slice(), &tag.as_bytes()[1..]].concat();
        assert!(!asked(&quoted_inside));
    }

    /// A field is one list however many lines it is sent in (`|` parts them here), a `*` is
    /// all of it or nothing, and a tag ends with its closing quote.
    #[test]
    fn if_match_is_one_list_of_whole_tags_or_a_star_alone() {
        let tag = strong(&[b"x"]);
        for (value, matches) in [
            ("TAG", true),
            ("*", true),
            (" \t*\t ", true),
            ("\"stale\", TAG", true),
            ("\"stale\"|TAG", true),
            ("TAG \t, \"stale\"", true),
            ("TAG,\"stale\"", true),
            (", ,TAG,,", true),
            ("|TAG|", true),
            ("\"a,b\", TAG", true),
            ("\"stale\", *", false),
            ("*, \"stale\"", false),
            ("\"stale\"|*", false),
            ("*|\"stale\"", false),
            ("*|*", false),
            ("**", false),
            ("TAGjunk", false),
            ("TAG junk", false),
            ("TAGTAG", false),
            ("TAG, \"stale\"junk", false),
            ("\"stale\"junk, TAG", false),
            ("junkTAG", false),
            ("\"a, TAG", false),
            ("W/TAG", false),
            ("", false),
            (",", false),
        ] {
            let mut headers = HeaderMap::new();
            for line in value.replace("TAG", &tag).split('|') {
                headers.append(IF_MATCH, HeaderValue::from_str(line).unwrap());
            }
            assert_eq!(if_match_matches(&headers, &tag), matches, "{value:?}");
        }
        assert!(!if_match_matches(&HeaderMap::new(), &tag), "no field");
    }
}
