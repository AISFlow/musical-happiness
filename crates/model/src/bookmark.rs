//! SSRF-safe `/북마크` web preview metadata wire types and plain-text sanitizers.
//!
//! Intentionally omits any third-party image/favicon URL fields so reader browsers never
//! hotlink external hosts or leak reader IP addresses (PIPA zero-IP-leak invariant).

use serde::{Deserialize, Serialize};

use crate::hidden::is_invisible_or_control;
use crate::text_cut::ellipsized;

/// Maximum input/output URL scalar count.
pub const BOOKMARK_URL_MAX_CHARS: usize = 2048;

/// Maximum canonical host/domain badge scalar count.
pub const BOOKMARK_DOMAIN_MAX_CHARS: usize = 253;

/// Maximum sanitized plain-text title scalar count.
pub const BOOKMARK_TITLE_MAX_CHARS: usize = 240;

/// Maximum sanitized plain-text description scalar count.
pub const BOOKMARK_DESCRIPTION_MAX_CHARS: usize = 400;

/// Maximum sanitized plain-text site name scalar count.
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
/// collapses runs of whitespace, and caps length at `max_chars` with an ellipsis.
#[must_use]
pub fn sanitize_bookmark_text(raw: &str, max_chars: usize) -> String {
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
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else if max_chars == 0 {
        String::new()
    } else {
        ellipsized(&collapsed, max_chars - 1)
    }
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
}
