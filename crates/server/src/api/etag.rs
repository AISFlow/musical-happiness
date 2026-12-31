//! The validators of answers a client keeps and asks about again (RFC 9110 §8.8.3):
//! strong entity tags made from what the answer is of, and `If-Match` and
//! `If-None-Match` compared with them (§13.1.1, §13.1.2).

use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue};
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

/// Whether the request's `If-Match` names `current_etag`, a strong one, or is `*` and
/// nothing else, compared strongly as RFC 9110 §13.1.1 asks: a tag marked weak is the same
/// as none. The lines of a field sent in several are one list, as if a comma parted them
/// (§5.3). Not so for a request without the header: whether that is let through is the
/// caller's to say.
///
/// A list that is not well made names nothing, one with a space or a tab in a tag's quotes
/// among them: where its tags begin and end is a guess, and what the condition guards is
/// refused.
pub(super) fn if_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    let field = if_match_field(headers);
    is_any(&field) || strong_tags(&field).contains(&current_etag.as_bytes())
}

/// Whether the request's `If-Match` lets it through to what has `current_etag`: one without
/// the header is, and one whose header [`if_match_matches`].
pub(super) fn if_match_allows(headers: &HeaderMap, current_etag: &str) -> bool {
    !headers.contains_key(IF_MATCH) || if_match_matches(headers, current_etag)
}

/// Whether the request's `If-Match` is `*` and nothing else: what is there with no entity
/// tag to name, a collection, meets that alone.
pub(super) fn if_match_is_any(headers: &HeaderMap) -> bool {
    is_any(&if_match_field(headers))
}

/// The strong tags the request's `If-Match` names, each with its quotes: what
/// [`if_match_matches`] compares, for a caller that compares again later, with what is
/// there by then. None for `*` ([`if_match_is_any`] tells that) and none for a list that
/// is not well made. A tag that is no text is left out: no tag of this server is one.
pub(super) fn if_match_tags(headers: &HeaderMap) -> Vec<String> {
    let field = if_match_field(headers);
    let named = strong_tags(&field).into_iter();
    named
        .filter_map(|tag| str::from_utf8(tag).ok().map(str::to_owned))
        .collect()
}

/// The strong tags of the `If-Match` value `field`, each with its quotes. A list that is
/// not well made has none.
fn strong_tags(field: &[u8]) -> Vec<&[u8]> {
    let mut strong = Vec::new();
    for tag in tags(field) {
        if !tag.is_whole {
            return Vec::new();
        }
        if !tag.is_weak {
            strong.push(tag.quoted);
        }
    }
    strong
}

/// The request's `If-Match` as one field value: its lines, a comma between them (§5.3).
fn if_match_field(headers: &HeaderMap) -> Vec<u8> {
    let lines = headers.get_all(IF_MATCH).iter();
    lines
        .map(HeaderValue::as_bytes)
        .collect::<Vec<_>>()
        .join(b", ".as_slice())
}

/// Whether a line of the request's `If-None-Match` names `current_etag`, or is `*`, compared
/// weakly as RFC 9110 §13.1.2 asks: a `W/` before a tag is not looked at.
///
/// A tag is named in a list that is not well made as well. This condition refuses by what it
/// names, a write over WebDAV among them, and not to see the tag would let that through.
/// An element that is no tag names nothing, an empty `current_etag` neither.
pub(super) fn if_none_match_matches(headers: &HeaderMap, current_etag: &str) -> bool {
    let current = current_etag.as_bytes();
    let mut lines = headers.get_all(IF_NONE_MATCH).iter();
    lines.any(|line| {
        let line = line.as_bytes();
        is_any(line) || tags(line).any(|tag| !tag.quoted.is_empty() && tag.quoted == current)
    })
}

/// Whether a field value is `*`: any current representation.
fn is_any(value: &[u8]) -> bool {
    value.trim_ascii() == b"*"
}

/// Whether `byte` may stand in the quotes of an entity tag (RFC 9110 §8.8.3, `etagc`): a
/// visible one that is no quote, or `obs-text`. A space, a tab and a control byte may not.
const fn is_etagc(byte: u8) -> bool {
    matches!(byte, 0x21 | 0x23..=0x7E | 0x80..)
}

/// An entity tag in a list of them.
struct ListedTag<'a> {
    /// Marked with a `W/`.
    is_weak: bool,
    /// The tag with its quotes, and without the `W/`; empty where the element is no tag.
    quoted: &'a [u8],
    /// A tag of bytes a tag may hold ([`is_etagc`]), and nothing but space comes between
    /// it and the next comma, or the end.
    is_whole: bool,
}

/// The entity tags of the field value `list`. It is read as bytes, tag by tag: a tag runs
/// to its closing quote over any byte, a comma among them, and is whole only with bytes a
/// tag may hold between its quotes (RFC 9110 §8.8.3: `obs-text` included, a space not).
/// An element with no quote where a tag begins runs to the next comma: an empty one is
/// passed over, and any other is told as one that is not whole and names nothing.
fn tags(list: &[u8]) -> impl Iterator<Item = ListedTag<'_>> {
    let mut rest = Some(list);
    std::iter::from_fn(move || {
        while let Some(list) = rest {
            let element = list.trim_ascii_start();
            let weak = element.strip_prefix(b"W/");
            let opaque = weak.unwrap_or(element);
            let closing = opaque
                .strip_prefix(b"\"")
                .and_then(|inside| inside.iter().position(|&byte| byte == b'"'));
            // A quoted tag runs to its closing quote, over any comma it holds.
            let (quoted, after) = opaque.split_at(closing.map_or(0, |at| at + 2));
            let comma = after.iter().position(|&byte| byte == b',');
            rest = comma.map(|comma| &after[comma + 1..]);
            let after_is_blank = after[..comma.unwrap_or(after.len())]
                .trim_ascii()
                .is_empty();
            if closing.is_some() || weak.is_some() || !after_is_blank {
                let is_tag = closing.is_some_and(|at| opaque[1..=at].iter().copied().all(is_etagc));
                return Some(ListedTag {
                    is_weak: weak.is_some(),
                    quoted,
                    is_whole: is_tag && after_is_blank,
                });
            }
        }
        None
    })
}

/// `If-Match` fields and whether each names `TAG`, which stands for the current tag, for
/// the tests of all that read the header, here and where a request is refused by it. A
/// field is one list however many lines it is sent in (`|` parts them here), a `*` is all
/// of it or nothing, a tag ends with its closing quote, and a weak one names nothing.
#[cfg(test)]
pub(super) const IF_MATCH_FIELDS: [(&str, bool); 33] = [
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
    ("\"caf\u{e9}\", TAG", true),
    ("\"a b\", TAG", false),
    ("TAG, \"a\tb\"", false),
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
    ("junk, TAG", false),
    ("TAG, junk", false),
    ("W/, TAG", false),
    ("TAG, \"open", false),
    ("\"a, TAG", false),
    ("W/TAG", false),
    ("", false),
    (",", false),
];

/// The headers of a request whose `If-Match` is `field` of [`IF_MATCH_FIELDS`], `tag`
/// being the current one.
#[cfg(test)]
pub(super) fn if_match_headers(field: &str, tag: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for line in field.replace("TAG", tag).split('|') {
        // As bytes: `obs-text` is no visible ASCII, which is all a `str` may bring.
        headers.append(IF_MATCH, HeaderValue::from_bytes(line.as_bytes()).unwrap());
    }
    headers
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

    #[test]
    fn if_match_is_one_list_of_whole_tags_or_a_star_alone() {
        let tag = strong(&[b"x"]);
        for (field, matches) in IF_MATCH_FIELDS {
            let headers = if_match_headers(field, &tag);
            assert_eq!(if_match_matches(&headers, &tag), matches, "{field:?}");
            assert_eq!(if_match_allows(&headers, &tag), matches, "{field:?}");
            assert_eq!(if_match_is_any(&headers), field.trim() == "*", "{field:?}");
            // Who compares later is given the tag where it is named, and nothing for `*`.
            let is_listed = matches && field.trim() != "*";
            assert_eq!(
                if_match_tags(&headers).contains(&tag),
                is_listed,
                "{field:?}"
            );
        }
        let none = HeaderMap::new();
        assert!(
            !if_match_matches(&none, &tag) && !if_match_is_any(&none),
            "no field"
        );
        assert!(if_match_allows(&none, &tag), "no field lets through");
    }

    /// `If-None-Match` refuses a write by what it names, so a tag, or a `*` on a line of its
    /// own, is seen in a field that is no list as well.
    #[test]
    fn if_none_match_sees_the_tag_in_a_list_that_is_not_well_made() {
        let tag = strong(&[b"x"]);
        for (value, matches) in [
            ("TAGjunk", true),
            ("\"stale\"junk, TAG", true),
            ("W/TAG junk", true),
            ("junk, TAG", true),
            ("TAG, junk", true),
            ("W/, TAG", true),
            ("\"a b\", TAG", true),
            ("\"stale\"|TAG", true),
            ("\"stale\"|*", true),
            ("*|\"stale\"", true),
            ("\"stale\"|\"other\"", false),
            ("\"a, TAG", false),
            ("", false),
        ] {
            let mut headers = HeaderMap::new();
            for line in value.replace("TAG", &tag).split('|') {
                headers.append(IF_NONE_MATCH, HeaderValue::from_str(line).unwrap());
            }
            assert_eq!(if_none_match_matches(&headers, &tag), matches, "{value:?}");
        }
        assert!(!if_none_match_matches(&HeaderMap::new(), &tag), "no field");
        // An element that is no tag has no name, and is not the tag of what has none.
        let mut junk = HeaderMap::new();
        junk.insert(IF_NONE_MATCH, HeaderValue::from_static("junk, W/"));
        assert!(!if_none_match_matches(&junk, ""), "no tag at all");
    }
}
