//! Anchored inline text-range comment threads and their messages.
//!
//! Each thread attaches to a live document block (a Wiki page, a Board card, or a
//! Course unit), carries a fallback `anchor_quote` for when surrounding prose shifts,
//! and holds an ordered list of plain-text messages with `@mention` extraction.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

use crate::auth::USERNAME_MAX_LENGTH;
use crate::id::is_id;
use crate::refusal::{RefusalReason, Refusals};

/// Longest fallback quote stored on an inline comment thread, in Unicode scalar values.
pub const INLINE_COMMENT_ANCHOR_MAX_CHARS: usize = 500;

/// Longest message body in an inline comment thread, in Unicode scalar values.
pub const INLINE_COMMENT_BODY_MAX_CHARS: usize = 4_000;

/// Most inline comment threads allowed on a single block.
pub const INLINE_COMMENT_THREADS_PER_BLOCK_MAX: usize = 300;

/// Most messages allowed inside a single inline comment thread.
pub const INLINE_COMMENT_MESSAGES_PER_THREAD_MAX: usize = 100;

/// Most messages all threads of one block hold together, so that listing them is bounded.
pub const INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX: usize = 2_000;

/// Most characters the messages of all threads of one block hold together.
pub const INLINE_COMMENT_CHARS_PER_BLOCK_MAX: usize = 500_000;

/// Most distinct mentions accepted or extracted per inline comment message.
pub const INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX: usize = 50;

/// Resolution state of an inline comment thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineCommentStatus {
    /// Active discussion thread.
    #[default]
    Open,
    /// Resolved discussion thread.
    Resolved,
}

impl InlineCommentStatus {
    /// Wire and database representation (`"open"` or `"resolved"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
        }
    }
}

impl fmt::Display for InlineCommentStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Error returned when parsing an unknown inline comment thread status.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid inline comment status: {0:?}")]
pub struct ParseInlineCommentStatusError(pub String);

impl FromStr for InlineCommentStatus {
    type Err = ParseInlineCommentStatusError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "open" => Ok(Self::Open),
            "resolved" => Ok(Self::Resolved),
            other => Err(ParseInlineCommentStatusError(other.to_owned())),
        }
    }
}

/// Query filter for listing inline comment threads (`open`, `resolved`, or `all`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineCommentStatusFilter {
    /// Only open threads.
    Open,
    /// Only resolved threads.
    Resolved,
    /// Both open and resolved threads.
    #[default]
    All,
}

impl InlineCommentStatusFilter {
    /// Wire query representation (`"open"`, `"resolved"`, or `"all"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::All => "all",
        }
    }
}

impl fmt::Display for InlineCommentStatusFilter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Error returned when parsing an unknown inline comment status filter.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid inline comment status filter: {0:?}")]
pub struct ParseInlineCommentStatusFilterError(pub String);

impl FromStr for InlineCommentStatusFilter {
    type Err = ParseInlineCommentStatusFilterError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "open" => Ok(Self::Open),
            "resolved" => Ok(Self::Resolved),
            "all" => Ok(Self::All),
            other => Err(ParseInlineCommentStatusFilterError(other.to_owned())),
        }
    }
}

/// One message inside an inline comment thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InlineCommentMessage {
    /// Unique identifier of the message.
    pub id: String,
    /// Identifier of the owning thread.
    pub thread_id: String,
    /// Identifier of the message's author, or `None` after account erasure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    /// Message text (`1..=4,000` characters).
    pub body: String,
    /// When the message was last edited, in Unix milliseconds, if ever edited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<i64>,
    /// When the message was created, in Unix milliseconds.
    pub created_at: i64,
}

/// One anchored inline comment thread on a block, with its ordered messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InlineCommentThread {
    /// Unique identifier of the thread (matched by the editor's `inlineComment` mark).
    pub id: String,
    /// Workspace holding the block.
    pub workspace_id: String,
    /// Container (wiki, board, or course) holding the block.
    pub container_id: String,
    /// Block (page, card, or unit) this thread is anchored to.
    pub block_id: String,
    /// Fallback excerpt captured when the thread was created (`<= 500` characters).
    pub anchor_quote: String,
    /// Whether the thread is open or resolved.
    pub status: InlineCommentStatus,
    /// Author of the thread, or `None` after account erasure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Who resolved the thread, or `None` when open or after account erasure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
    /// When the thread was resolved, in Unix milliseconds, if resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<i64>,
    /// When the thread was created, in Unix milliseconds.
    pub created_at: i64,
    /// When the thread or its messages last changed, in Unix milliseconds.
    pub updated_at: i64,
    /// Messages in the thread, oldest first.
    pub messages: Vec<InlineCommentMessage>,
}

/// Request payload to create an inline comment thread with its initial message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewInlineCommentThread {
    /// Fallback excerpt of the selected prose (`<= 500` characters).
    #[serde(default)]
    pub anchor_quote: String,
    /// Initial message text (`1..=4,000` characters).
    pub body: String,
    /// Optional explicit user IDs mentioned in this message (up to 50).
    #[serde(default)]
    pub mentions: Vec<String>,
}

/// Validated payload to create an inline comment thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedNewInlineCommentThread {
    /// Validated fallback excerpt (`<= 500` characters, no NUL).
    pub anchor_quote: String,
    /// Validated non-empty body (`1..=4,000` characters, no NUL).
    pub body: String,
    /// Deduplicated explicit mentioned user IDs.
    pub mentioned_user_ids: Vec<String>,
    /// Deduplicated `@handle` tokens extracted from `body` in lowercase.
    pub mentioned_handles: Vec<String>,
}

impl NewInlineCommentThread {
    /// Validates and normalizes the request into a [`CheckedNewInlineCommentThread`].
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field (`anchorQuote`, `body`, `mentions`).
    pub fn check_request(self) -> Result<CheckedNewInlineCommentThread, Refusals> {
        let mut refused = Refusals::new();
        let anchor_quote = validate_anchor_quote(&self.anchor_quote, &mut refused);
        let body = validate_body(&self.body, &mut refused);
        let mentioned_user_ids = validate_mentions(self.mentions, &mut refused);
        refused.into_result()?;
        let mentioned_handles = extract_mention_handles(&body);
        Ok(CheckedNewInlineCommentThread {
            anchor_quote,
            body,
            mentioned_user_ids,
            mentioned_handles,
        })
    }
}

/// Request payload to post a reply in an inline comment thread.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewInlineCommentMessage {
    /// Message text (`1..=4,000` characters).
    pub body: String,
    /// Optional explicit user IDs mentioned in this reply (up to 50).
    #[serde(default)]
    pub mentions: Vec<String>,
}

/// Request payload to edit an existing inline comment message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InlineCommentMessagePatch {
    /// Replacement message text (`1..=4,000` characters).
    pub body: String,
    /// Optional explicit user IDs mentioned in the edited message (up to 50).
    #[serde(default)]
    pub mentions: Vec<String>,
}

/// Validated message text and extracted mention targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedInlineCommentMessage {
    /// Validated non-empty body (`1..=4,000` characters, no NUL).
    pub body: String,
    /// Deduplicated explicit mentioned user IDs.
    pub mentioned_user_ids: Vec<String>,
    /// Deduplicated `@handle` tokens extracted from `body` in lowercase.
    pub mentioned_handles: Vec<String>,
}

impl NewInlineCommentMessage {
    /// Validates and normalizes the reply payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field (`body`, `mentions`).
    pub fn check_request(self) -> Result<CheckedInlineCommentMessage, Refusals> {
        check_message_fields(&self.body, self.mentions)
    }
}

impl InlineCommentMessagePatch {
    /// Validates and normalizes the edit payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field (`body`, `mentions`).
    pub fn check_request(self) -> Result<CheckedInlineCommentMessage, Refusals> {
        check_message_fields(&self.body, self.mentions)
    }
}

fn check_message_fields(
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

fn validate_anchor_quote(raw: &str, refused: &mut Refusals) -> String {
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

fn validate_body(raw: &str, refused: &mut Refusals) -> String {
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

fn validate_mentions(raw: Vec<String>, refused: &mut Refusals) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_handles_ignores_emails_and_trailing_punctuation() {
        let handles = extract_mention_handles(
            "Hi @Alice, please ask @bob.smith. Skip mail@example.com and @alice again (@carol_1)!",
        );
        assert_eq!(handles, vec!["alice", "bob.smith", "carol_1"]);
    }

    #[test]
    fn new_thread_validates_bounds_and_nul() {
        let ok = NewInlineCommentThread {
            anchor_quote: "  선택된 문장  ".to_owned(),
            body: "확인 부탁해요 @Reviewer".to_owned(),
            mentions: vec![
                "01930000-0000-7000-8000-000000000001".to_owned(),
                "01930000-0000-7000-8000-000000000001".to_owned(),
            ],
        }
        .check_request()
        .expect("valid thread");
        assert_eq!(ok.anchor_quote, "선택된 문장");
        assert_eq!(ok.mentioned_user_ids.len(), 1);
        assert_eq!(ok.mentioned_handles, vec!["reviewer"]);

        let too_long_quote = NewInlineCommentThread {
            anchor_quote: "가".repeat(INLINE_COMMENT_ANCHOR_MAX_CHARS + 1),
            body: "ok".to_owned(),
            mentions: Vec::new(),
        }
        .check_request();
        assert!(too_long_quote.is_err());

        let empty_body = NewInlineCommentThread {
            anchor_quote: "quote".to_owned(),
            body: "   ".to_owned(),
            mentions: Vec::new(),
        }
        .check_request();
        assert!(empty_body.is_err());

        let nul_body = NewInlineCommentThread {
            anchor_quote: "quote".to_owned(),
            body: "bad\0text".to_owned(),
            mentions: Vec::new(),
        }
        .check_request();
        assert!(nul_body.is_err());
    }

    #[test]
    fn status_and_filter_round_trip() {
        assert_eq!(
            "open".parse::<InlineCommentStatus>(),
            Ok(InlineCommentStatus::Open)
        );
        assert_eq!(
            "resolved".parse::<InlineCommentStatus>(),
            Ok(InlineCommentStatus::Resolved)
        );
        assert!("closed".parse::<InlineCommentStatus>().is_err());

        assert_eq!(
            "all".parse::<InlineCommentStatusFilter>(),
            Ok(InlineCommentStatusFilter::All)
        );
        assert!("other".parse::<InlineCommentStatusFilter>().is_err());
    }
}
