//! SSRF-safe `/북마크` web preview metadata wire types and plain-text sanitizers.
//!
//! Intentionally omits any third-party image/favicon URL fields so reader browsers never
//! hotlink external hosts or leak reader IP addresses (PIPA zero-IP-leak invariant).

use serde::{Deserialize, Serialize};

use crate::hidden::is_invisible_or_control;

/// Whether a bookmark card's `url` is an absolute web address the allowlist takes.
pub use crate::allowlist::is_bookmark_url;

/// Maximum input/output URL length, in bytes (a URL as the server writes it is ASCII).
pub const BOOKMARK_URL_MAX_CHARS: usize = 2048;

// The lengths below are in UTF-16 code units, as the editor's allowlist counts the
// attributes of a bookmark card: a title cut to fewer characters may still be longer
// than the card takes (an emoji is two units).

/// Maximum canonical host/domain badge length, in UTF-16 code units.
pub const BOOKMARK_DOMAIN_MAX_CHARS: usize = 253;

/// Maximum sanitized plain-text title length, in UTF-16 code units.
pub const BOOKMARK_TITLE_MAX_CHARS: usize = 240;

/// Maximum sanitized plain-text description length, in UTF-16 code units.
pub const BOOKMARK_DESCRIPTION_MAX_CHARS: usize = 400;

/// Maximum sanitized plain-text site name length, in UTF-16 code units.
pub const BOOKMARK_SITE_NAME_MAX_CHARS: usize = 120;

/// Request body for `POST /w/{workspaceId}/bookmarks/unfurl`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnfurlBookmarkRequest {
    /// Target `http://` or `https://` URL to unfurl.
    pub url: String,
    /// Optional container identifier where the bookmark is being inserted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
}

/// Sanitized web preview card metadata returned by `POST /w/{workspaceId}/bookmarks/unfurl`.
///
/// Contains only plain text and the validated URL/domain — never third-party image URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnfurledBookmark {
    /// Resolved `http://` or `https://` URL (credentials stripped, capped at 2,048 chars).
    pub url: String,
    /// Lowercase host/domain badge.
    pub domain: String,
    /// Sanitized plain-text title (falls back to `domain` when the page has no title).
    pub title: String,
    /// Sanitized plain-text description (`""` when absent).
    pub description: String,
    /// Sanitized plain-text site name (`""` when absent).
    pub site_name: String,
}

/// Sanitizes untrusted HTML metadata into a single plain-text line: replaces ASCII
/// whitespace (`\r`, `\n`, `\t`) with spaces, strips invisible/control/bidi characters,
/// collapses runs of whitespace, and caps length at `max_units` UTF-16 code units, cut
/// between whole characters, with an ellipsis as the last unit when cut.
#[must_use]
pub fn sanitize_bookmark_text(raw: &str, max_units: usize) -> String {
    let mut collapsed = String::new();
    let mut in_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !collapsed.is_empty() {
                in_space = true;
            }
            continue;
        }
        if is_invisible_or_control(ch) {
            continue;
        }
        if in_space {
            collapsed.push(' ');
            in_space = false;
        }
        collapsed.push(ch);
    }
    if collapsed.encode_utf16().count() <= max_units {
        return collapsed;
    }
    let Some(room) = max_units.checked_sub(1) else {
        return String::new();
    };
    let mut used = 0;
    let end = collapsed
        .char_indices()
        .find(|(_, ch)| {
            used += ch.len_utf16();
            used > room
        })
        .map_or(collapsed.len(), |(at, _)| at);
    collapsed.truncate(end);
    collapsed.push('…');
    collapsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_whitespace_bidi_and_length() {
        assert_eq!(
            sanitize_bookmark_text("  Hello \n\t\u{202E}World\u{200B}  ", 40),
            "Hello World"
        );
        let long = "가".repeat(300);
        let cut = sanitize_bookmark_text(&long, BOOKMARK_TITLE_MAX_CHARS);
        assert_eq!(cut.chars().count(), BOOKMARK_TITLE_MAX_CHARS);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_title_of_emoji_fits_the_card_in_utf16_units() {
        // The editor's allowlist counts a card's title in UTF-16 code units: a title cut
        // by characters alone would be twice too long and the card refused.
        let emoji = "😀".repeat(300);
        let cut = sanitize_bookmark_text(&emoji, BOOKMARK_TITLE_MAX_CHARS);
        // 119 whole emoji (238 units) and the ellipsis: a 120th would not leave it room.
        assert_eq!(
            cut.encode_utf16().count(),
            BOOKMARK_TITLE_MAX_CHARS - 1,
            "{cut}"
        );
        assert_eq!(cut.chars().filter(|ch| *ch == '😀').count(), 119, "{cut}");
        assert!(cut.ends_with('…'), "{cut}");
        // A pair is never split: one unit short of a whole emoji leaves it out.
        let odd = sanitize_bookmark_text(&format!("a{emoji}"), 6);
        assert_eq!(odd, "a😀😀…", "{odd}");
        assert_eq!(sanitize_bookmark_text("abc", 0), "");
        assert_eq!(sanitize_bookmark_text("abc", 3), "abc");
    }
}
