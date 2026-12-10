//! The Atlassian Document Format (what Jira Cloud's API gives a description and a
//! comment in) as Markdown: paragraphs, headings, lists and task lists, code blocks,
//! quotes, panels as callouts, expands as toggles, rules, tables, and text with its
//! strong, emphasis, code, strike and link marks; mentions, emoji, statuses, dates and
//! cards as their text. Media (files Jira keeps) is not fetched: it is left out.
//!
//! A text is kept as the JSON it came as until it is converted, one at a time. Its
//! tree holds only what shows ([`tree`]), and its Markdown is written into one buffer
//! held to [`markdown_bound`] of that JSON as it is written ([`write`]): past it, the
//! document is written as its text alone. A text past [`MOST_TEXT_BYTES`] of JSON or
//! [`tree::MOST_NODES`] nodes is not converted: its issue is imported without it.

mod members;
mod tree;
mod write;

use serde::Deserialize;
use serde_json::value::RawValue;

use super::Deadline;
use super::jira_markup::jira_to_markdown;
use super::text::{MOST_TEXT_BYTES, markdown_bound, plain_markdown};
use tree::{MOST_NODES, Node};

/// A description or comment as Jira's API gives it: an ADF document (an object, as
/// version 3 gives it) or wiki markup (text, version 2); anything else is no text.
#[derive(Debug, Default, Deserialize)]
#[serde(transparent)]
pub(crate) struct RichText(Option<Box<RawValue>>);

/// Why a description or comment is not converted, and is left out of its issue.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Unread {
    #[error("it is more than {MOST_TEXT_BYTES} bytes of JSON, more than a body holds")]
    TooLong,
    #[error("it has more than {MOST_NODES} nodes, more than a body holds")]
    TooManyNodes,
    #[error("it cannot be read: {0}")]
    Malformed(serde_json::Error),
}

impl RichText {
    /// The text as Markdown, its markup read until `deadline`.
    ///
    /// # Errors
    ///
    /// Returns why a text past [`MOST_TEXT_BYTES`] of JSON or [`MOST_NODES`] nodes, or of
    /// JSON that is none, is not converted.
    pub(crate) fn to_markdown(&self, deadline: Deadline) -> Result<String, Unread> {
        let Some(raw) = &self.0 else {
            return Ok(String::new());
        };
        let json = raw.get();
        if json.len() > MOST_TEXT_BYTES {
            return Err(Unread::TooLong);
        }
        Ok(match json.as_bytes().first() {
            Some(b'"') => jira_to_markdown(
                &serde_json::from_str::<String>(json).map_err(Unread::Malformed)?,
                deadline,
            ),
            Some(b'{') => {
                let document = Node::read(json)?;
                write::markdown(&document, markdown_bound(json.len()))
                    .unwrap_or_else(|| plain_text(&document))
            }
            _ => String::new(),
        })
    }
}

/// The text of a document's nodes, in order, as plain text.
fn plain_text(document: &Node) -> String {
    let mut words = Vec::new();
    let mut stack = vec![document];
    while let Some(node) = stack.pop() {
        if !node.text.is_empty() {
            words.push(&*node.text);
        }
        stack.extend(node.content.iter().rev());
    }
    plain_markdown(&words.join(" "))
}
