//! Input validation and `@mention` handle extraction for inline comment threads and messages.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::{
    CheckedInlineCommentAnchor, CheckedInlineCommentMessage, INLINE_COMMENT_ANCHOR_MAX_CHARS,
    INLINE_COMMENT_ANCHOR_POSITION_MAX_BYTES, INLINE_COMMENT_BODY_MAX_CHARS,
    INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX, InlineCommentAnchor,
};
use crate::auth::USERNAME_MAX_LENGTH;
use crate::id::is_id;
use crate::refusal::{RefusalReason, Refusals};

pub(super) fn check_message_fields(
    raw_body: &str,
    raw_mentions: Vec<String>,
) -> Result<CheckedInlineCommentMessage, Refusals> {
    let mut refused = Refusals::new();
    let body = validate_body(raw_body, &mut refused);
    let mentioned_user_ids = validate_mentions(raw_mentions, &mut refused);
    refused.into_result()?;
    let mentioned_handles = extract_mention_handles(&body);
    Ok(CheckedInlineCommentMessage {
        body,
        mentioned_user_ids,
        mentioned_handles,
    })
}

pub(super) fn validate_anchor_quote(raw: &str, refused: &mut Refusals) -> String {
    let trimmed = raw.trim().to_owned();
    if trimmed.contains('\0') {
        refused.refuse(
            "anchorQuote",
            RefusalReason::Invalid,
            "anchor quote cannot contain NUL characters",
        );
    } else if trimmed.chars().count() > INLINE_COMMENT_ANCHOR_MAX_CHARS {
        refused.refuse(
            "anchorQuote",
            RefusalReason::TooLong,
            format!("anchor quote is at most {INLINE_COMMENT_ANCHOR_MAX_CHARS} characters"),
        );
    }
    trimmed
}

pub(super) fn validate_anchor(
    raw: &InlineCommentAnchor,
    refused: &mut Refusals,
) -> Option<CheckedInlineCommentAnchor> {
    let decode = |position: &str| {
        STANDARD
            .decode(position)
            .ok()
            .filter(|bytes| (1..=INLINE_COMMENT_ANCHOR_POSITION_MAX_BYTES).contains(&bytes.len()))
    };
    let decoded = (raw.start.len() <= 2 * INLINE_COMMENT_ANCHOR_POSITION_MAX_BYTES
        && raw.end.len() <= 2 * INLINE_COMMENT_ANCHOR_POSITION_MAX_BYTES)
        .then(|| decode(&raw.start).zip(decode(&raw.end)))
        .flatten();
    let Some((start, end)) = decoded else {
        refused.refuse(
            "anchor",
            RefusalReason::Invalid,
            "an anchor is two relative positions in base64",
        );
        return None;
    };
    Some(CheckedInlineCommentAnchor { start, end })
}

pub(super) fn validate_body(raw: &str, refused: &mut Refusals) -> String {
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() {
        refused.refuse(
            "body",
            RefusalReason::Required,
            "an inline comment message has a body",
        );
    } else if trimmed.contains('\0') {
        refused.refuse(
            "body",
            RefusalReason::Invalid,
            "message body cannot contain NUL characters",
        );
    } else if trimmed.chars().count() > INLINE_COMMENT_BODY_MAX_CHARS {
        refused.refuse(
            "body",
            RefusalReason::TooLong,
            format!("message body is at most {INLINE_COMMENT_BODY_MAX_CHARS} characters"),
        );
    }
    trimmed
}

pub(super) fn validate_mentions(raw: Vec<String>, refused: &mut Refusals) -> Vec<String> {
    if raw.len() > INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX {
        refused.refuse(
            "mentions",
            RefusalReason::TooLong,
            format!("a message mentions at most {INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX} users"),
        );
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for id in raw {
        if !is_id(&id) {
            refused.refuse(
                "mentions",
                RefusalReason::Invalid,
                "each mentioned user must be a valid identifier",
            );
            return Vec::new();
        }
        if seen.insert(id.clone()) {
            out.push(id);
        }
    }
    out
}

/// Extracts distinct lowercase `@handle` tokens from plain comment text.
///
/// Ignores email-like occurrences where `@` immediately follows an ASCII alphanumeric,
/// `.`, `_`, or `-` character, strips trailing punctuation (`.` / `_` / `-`), and caps the
/// result at [`INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX`].
#[must_use]
pub fn extract_mention_handles(body: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut handles = Vec::new();
    let bytes = body.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'@' {
            at += 1;
            continue;
        }
        let preceded_by_word = at > 0 && is_handle_byte(bytes[at - 1]);
        at += 1;
        if preceded_by_word {
            continue;
        }
        let start = at;
        while at < bytes.len() && is_handle_byte(bytes[at]) {
            at += 1;
        }
        let raw = &body[start..at];
        let trimmed = raw.trim_end_matches(['.', '_', '-']);
        let valid = !trimmed.is_empty()
            && trimmed.len() <= USERNAME_MAX_LENGTH
            && trimmed.as_bytes()[0].is_ascii_alphanumeric();
        if valid {
            let lower = trimmed.to_ascii_lowercase();
            if seen.insert(lower.clone()) {
                handles.push(lower);
                if handles.len() >= INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX {
                    break;
                }
            }
        }
    }
    handles
}

const fn is_handle_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}
