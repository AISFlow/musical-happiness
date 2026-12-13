//! Anchored inline text-range comment threads and their messages.
//!
//! Each thread attaches to a live document block (a Wiki page, a Board card, or a
//! Course unit), carries a fallback `anchor_quote` for when surrounding prose shifts,
//! and holds an ordered list of plain-text messages with `@mention` extraction.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

use crate::auth::USERNAME_MAX_LENGTH;
use crate::id::is_id;
use crate::refusal::{RefusalReason, Refusals};

/// The marks of Suggest Edits, the other half of inline review: whether a mark's `meta` is
/// one, and whether a text node is a suggested insertion nobody accepted yet.
pub use crate::allowlist::{is_suggested_insertion, is_suggestion_meta};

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
    /// Answering `createInlineCommentThread` with an `anchor`: whether the server marked
    /// the text with the thread (not where the text changed meanwhile, or is all other
    /// threads'). Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored: Option<bool>,
}

/// Where a new thread's text is, for who may comment on a body but not write in it: the
/// start and end of the chosen text as relative positions of the Y library
/// (`Y.encodeRelativePosition`, version 1), in base64. The server marks the text between
/// them with the thread, as an editor's editor does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InlineCommentAnchor {
    /// Where the chosen text starts.
    pub start: String,
    /// Where the chosen text ends.
    pub end: String,
}

/// A checked [`InlineCommentAnchor`]: its two positions, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedInlineCommentAnchor {
    /// Where the chosen text starts.
    pub start: Vec<u8>,
    /// Where the chosen text ends.
    pub end: Vec<u8>,
}

/// The most bytes a relative position of an anchor takes: one names an item by its
/// client and clock (or a type by its name) in a few varints.
pub const INLINE_COMMENT_ANCHOR_POSITION_MAX_BYTES: usize = 64;

/// Request payload to create an inline comment thread with its initial message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewInlineCommentThread {
    /// Fallback excerpt of the selected prose (`<= 500` characters).
    #[serde(default)]
    #[schema(max_length = 500)]
    pub anchor_quote: String,
    /// Initial message text (`1..=4,000` characters).
    #[schema(min_length = 1, max_length = 4000)]
    pub body: String,
    /// Optional explicit user IDs mentioned in this message (up to 50).
    #[serde(default)]
    #[schema(max_items = 50)]
    pub mentions: Vec<String>,
    /// Where the text is, for a writer who may not write in the body.
    #[serde(default)]
    pub anchor: Option<InlineCommentAnchor>,
}

/// Validated payload to create an inline comment thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedNewInlineCommentThread {
    /// Validated fallback excerpt (`<= 500` characters, no NUL).
    pub anchor_quote: String,
    /// Where the text is, decoded.
    pub anchor: Option<CheckedInlineCommentAnchor>,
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
    /// Returns [`Refusals`] naming every invalid field (`anchorQuote`, `anchor`, `body`,
    /// `mentions`).
    pub fn check_request(self) -> Result<CheckedNewInlineCommentThread, Refusals> {
        let mut refused = Refusals::new();
        let anchor_quote = validate_anchor_quote(&self.anchor_quote, &mut refused);
        let anchor = self
            .anchor
            .and_then(|anchor| validate_anchor(&anchor, &mut refused));
        let body = validate_body(&self.body, &mut refused);
        let mentioned_user_ids = validate_mentions(self.mentions, &mut refused);
        refused.into_result()?;
        let mentioned_handles = extract_mention_handles(&body);
        Ok(CheckedNewInlineCommentThread {
            anchor_quote,
            anchor,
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
    #[schema(min_length = 1, max_length = 4000)]
    pub body: String,
    /// Optional explicit user IDs mentioned in this reply (up to 50).
    #[serde(default)]
    #[schema(max_items = 50)]
    pub mentions: Vec<String>,
}

/// Request payload to edit an existing inline comment message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InlineCommentMessagePatch {
    /// Replacement message text (`1..=4,000` characters).
    #[schema(min_length = 1, max_length = 4000)]
    pub body: String,
    /// Optional explicit user IDs mentioned in the edited message (up to 50).
    #[serde(default)]
    #[schema(max_items = 50)]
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

fn validate_anchor(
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
mod tests;
