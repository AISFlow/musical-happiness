//! The checks every text of a catalog and its entries goes through: trimmed, composed
//! (NFC) as the server stores text, no control character but a line break or a tab,
//! and no longer than its limit.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization as _;

use super::{
    ENTRY_MAPS_URL_MAX_CHARS, ENTRY_MAX_TAGS, ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_TAG_MAX_CHARS,
};
use crate::refusal::{RefusalReason, Refusals};

/// Maximum raw tag elements accepted before trimming and deduplication so a huge
/// array of blank or duplicate strings is refused in constant time.
const ENTRY_MAX_RAW_TAGS: usize = 64;
/// Upper bound on pre-NFC character count for a single tag (Unicode NFC merges at most
/// 4 scalars into 1, so anything longer cannot fit within [`ENTRY_TAG_MAX_CHARS`]).
const ENTRY_TAG_RAW_MAX_CHARS: usize = ENTRY_TAG_MAX_CHARS * 4;

/// How many words a search of entries looks for at most.
const MAX_SEARCH_WORDS: usize = 10;
/// The longest word a search of entries looks for, in characters.
const MAX_SEARCH_WORD_CHARS: usize = 100;

/// Whether a text may be empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blank {
    /// An empty text is refused (`required`).
    Refused,
    /// An empty text is kept.
    Allowed,
}

/// `raw` trimmed and composed, or a refusal naming `member`.
pub(super) fn clean_text(
    raw: &str,
    member: &str,
    max_chars: usize,
    blank: Blank,
    refused: &mut Refusals,
) -> String {
    let text: String = raw.trim().nfc().collect();
    if text.is_empty() {
        if blank == Blank::Refused {
            refused.refuse(member, RefusalReason::Required, "must not be blank");
        }
        return text;
    }
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        refused.refuse(
            member,
            RefusalReason::InvalidCharacters,
            "must not hold control characters",
        );
    } else if text.chars().count() > max_chars {
        refused.refuse(
            member,
            RefusalReason::TooLong,
            format!("must be at most {max_chars} characters"),
        );
    }
    text
}

/// A one-line text: [`clean_text`], refusing a line break as well.
pub(super) fn clean_line(
    raw: &str,
    member: &str,
    max_chars: usize,
    blank: Blank,
    refused: &mut Refusals,
) -> String {
    let text = clean_text(raw, member, max_chars, blank, refused);
    if text.contains(['\n', '\r']) {
        refused.refuse(member, RefusalReason::InvalidCharacters, "must be one line");
    }
    text
}

/// The tags, trimmed, composed and without repeats, or a refusal naming `tags`.
pub(super) fn clean_tags(raw: &[String], refused: &mut Refusals) -> Vec<String> {
    if raw.len() > ENTRY_MAX_RAW_TAGS {
        refused.refuse(
            "tags",
            RefusalReason::TooLong,
            format!("at most {ENTRY_MAX_TAGS} tags"),
        );
        return Vec::new();
    }
    let mut tags: Vec<String> = Vec::with_capacity(raw.len().min(ENTRY_MAX_TAGS));
    let mut seen: HashSet<String> = HashSet::with_capacity(raw.len().min(ENTRY_MAX_TAGS));
    for raw_tag in raw {
        let trimmed = raw_tag.trim().trim_start_matches('#');
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().take(ENTRY_TAG_RAW_MAX_CHARS + 1).count() > ENTRY_TAG_RAW_MAX_CHARS {
            refused.refuse(
                "tags",
                RefusalReason::Invalid,
                format!("each tag is 1..={ENTRY_TAG_MAX_CHARS} characters without spaces"),
            );
            return Vec::new();
        }
        let tag: String = trimmed.nfc().collect();
        if tag.chars().count() > ENTRY_TAG_MAX_CHARS
            || tag.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        {
            refused.refuse(
                "tags",
                RefusalReason::Invalid,
                format!("each tag is 1..={ENTRY_TAG_MAX_CHARS} characters without spaces"),
            );
            return Vec::new();
        }
        if !seen.insert(tag.clone()) {
            continue;
        }
        if tags.len() >= ENTRY_MAX_TAGS {
            refused.refuse(
                "tags",
                RefusalReason::TooLong,
                format!("at most {ENTRY_MAX_TAGS} tags"),
            );
            return Vec::new();
        }
        tags.push(tag);
    }
    tags
}

/// Sanitizes a percent-decoded URL label into a valid one-line place name: composed (NFC),
/// stripped of control characters (including NUL and line breaks), trimmed, capped at
/// [`ENTRY_PLACE_NAME_MAX_CHARS`], and checked with the one-line rules.
#[must_use]
pub fn clean_url_label(raw: &str) -> Option<String> {
    let stripped: String = raw
        .nfc()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(ENTRY_PLACE_NAME_MAX_CHARS)
        .collect();
    let mut refused = Refusals::new();
    let cleaned = clean_line(
        &stripped,
        "placeName",
        ENTRY_PLACE_NAME_MAX_CHARS,
        Blank::Allowed,
        &mut refused,
    );
    (refused.is_empty() && !cleaned.is_empty()).then_some(cleaned)
}

/// Whether `text` is an `https` address of printable characters. A link of another
/// scheme (`javascript:`, `data:`) would run or show what it holds where a client opens it.
pub(super) fn is_https_link(text: &str) -> bool {
    text.len() > 8
        && text
            .get(..8)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && !text.chars().any(|ch| ch.is_control() || ch.is_whitespace())
}

/// A link to a map: empty, or an `https` link ([`is_https_link`]) of at most
/// [`ENTRY_MAPS_URL_MAX_CHARS`] characters.
pub(super) fn clean_maps_url(raw: &str, refused: &mut Refusals) -> String {
    let url = raw.trim().to_owned();
    if url.is_empty() {
        return url;
    }
    if !is_https_link(&url) {
        refused.refuse(
            "mapsUrl",
            RefusalReason::InvalidFormat,
            "must be an https link",
        );
    } else if url.chars().count() > ENTRY_MAPS_URL_MAX_CHARS {
        refused.refuse(
            "mapsUrl",
            RefusalReason::TooLong,
            format!("must be at most {ENTRY_MAPS_URL_MAX_CHARS} characters"),
        );
    }
    url
}

/// An ISO 3166-1 alpha-2 country code in upper case, or a refusal naming `countryCode`.
pub(super) fn clean_country_code(raw: &str, refused: &mut Refusals) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    if code.is_empty() {
        return None;
    }
    if code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_uppercase()) {
        refused.refuse(
            "countryCode",
            RefusalReason::InvalidFormat,
            "must be two letters (ISO 3166-1 alpha-2)",
        );
        return None;
    }
    Some(code)
}

/// The words a search of entries looks for: `q` composed and split at white space, at
/// most ten words of at most 100 characters; what is past that is not looked for.
#[must_use]
pub fn search_words(q: &str) -> Vec<String> {
    let composed: String = q.nfc().collect();
    composed
        .split_whitespace()
        .filter(|word| !word.chars().any(char::is_control))
        .take(MAX_SEARCH_WORDS)
        .map(|word| word.chars().take(MAX_SEARCH_WORD_CHARS).collect())
        .collect()
}

/// The tag a list of entries is narrowed to, as tags are stored: without its leading
/// `#`, composed; `None` for one no entry could have.
#[must_use]
pub fn filter_tag(raw: &str) -> Option<String> {
    let tag: String = raw.trim().trim_start_matches('#').nfc().collect();
    let fits = !tag.is_empty()
        && tag.chars().count() <= ENTRY_TAG_MAX_CHARS
        && !tag.chars().any(|ch| ch.is_control() || ch.is_whitespace());
    fits.then_some(tag)
}
