//! Inline citations: `[@kim2026attention]`, `[@kim2026attention, p. 3]` and
//! `[@kim2026attention; @lee2025rag]` written in the text of a wiki page or a card, as
//! Pandoc writes them.
//!
//! The grammar is strict, so that ordinary text never reads as a citation: a group is a
//! `[` not preceded by `\`, items separated by `;`, and a `]`, with no other bracket
//! between; an item is optional spaces, `@`, a key ([`Citekey`]), optionally `,` and a
//! locator of 1 to [`MAX_LOCATOR_CHARS`] characters holding none of `[ ] @` nor a
//! control character, and optional spaces. A group of more than [`MAX_GROUP_ITEMS`]
//! items, or with one item that is none, is no citation. In a body
//! ([`cited_keys`]), a citation lies within one paragraph, heading or summary, across
//! the marks of its text but not across code, a formula, a mention, a reference or a
//! line break. `contracts/citation-vectors.json` holds the cases this module and the
//! web app's reader both answer.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::LibraryItemView;
use super::citekey::Citekey;
use crate::Body;

/// The most items one `[...]` group cites.
pub const MAX_GROUP_ITEMS: usize = 20;

/// The most characters of a locator (`p. 3`, `chap. 2`).
pub const MAX_LOCATOR_CHARS: usize = 100;

/// The most distinct keys one body cites that are read: the rest are not.
pub const MAX_BODY_CITEKEYS: usize = 200;

/// The nodes whose inline text a citation is written in.
const TEXT_BLOCKS: &[&str] = &["paragraph", "heading", "detailsSummary"];

/// What a key names for whoever asked (`resolveCitekeys`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CitekeyResolution {
    /// The key, as it was asked.
    pub key: String,
    /// The item it names for the reader, or none: no item the reader sees has the key.
    pub item: Option<LibraryItemView>,
    /// The reader's own private item of the key, where a paper shared in the workspace
    /// has it too and is the one it names: what the reader cited of their own now names
    /// that paper, and they are told so (no one else is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadowed_own: Option<LibraryItemView>,
}

/// The answer of `resolveCitekeys`: each key asked, once, in the order asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CitekeyResolutionResponse {
    /// What each key names.
    pub citations: Vec<CitekeyResolution>,
}

/// One cited item of a group: its key and, if given, its locator, trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiteItem {
    /// The key cited.
    pub key: Citekey,
    /// What follows the key's comma (`p. 3`), if anything.
    pub locator: Option<String>,
}

/// One `[...]` citation group of a text: where it is, in bytes, and what it cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationGroup {
    /// The byte offset of its `[`.
    pub start: usize,
    /// The byte offset just past its `]`.
    pub end: usize,
    /// What it cites, in order, a key cited twice kept twice.
    pub items: Vec<CiteItem>,
}

/// The citation groups of `text`, in order and not overlapping.
#[must_use]
pub fn find_citations(text: &str) -> Vec<CitationGroup> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find('[') {
        let start = from + offset;
        from = start + 1;
        // A `[` after an odd run of backslashes is escaped; after an even one, the
        // backslashes escape each other. Each run is read once: a `[` ends it.
        let backslashes = text[..start]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count();
        if backslashes % 2 == 1 {
            continue;
        }
        let rest = &text[start + 1..];
        let Some(close) = rest.find(']') else {
            break;
        };
        let inner = &rest[..close];
        // Every `[` before the last one inside closes at the same `]` with a `[` inside
        // too: the search goes on from that last one, so each byte is read once or twice.
        if let Some(last) = inner.rfind('[') {
            from = start + 1 + last;
            continue;
        }
        if let Some(items) = parse_items(inner) {
            let end = start + 1 + close + 1;
            found.push(CitationGroup { start, end, items });
            from = end;
        }
    }
    found
}

/// The keys `body` cites, each once (keys of one fold are one, the first spelling
/// kept), in the order they come, at most [`MAX_BODY_CITEKEYS`].
#[must_use]
pub fn cited_keys(body: &Body) -> Vec<Citekey> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for segment in text_segments(body.document()) {
        for group in find_citations(&segment) {
            for item in group.items {
                if keys.len() == MAX_BODY_CITEKEYS {
                    return keys;
                }
                if seen.insert(item.key.folded()) {
                    keys.push(item.key);
                }
            }
        }
    }
    keys
}

/// The runs of text of `document` a citation may lie in, in document order: the text of
/// each paragraph, heading and summary, cut where code, a formula, a mention, a
/// reference or a line break comes. The tree is walked with a stack of its own, so a
/// document of any depth costs no recursion.
#[must_use]
pub fn text_segments(document: &impl crate::BodyDocumentRef) -> Vec<String> {
    let mut segments = Vec::new();
    let mut stack: Vec<&Value> = vec![&document.as_body_document().0];
    while let Some(node) = stack.pop() {
        let Some(children) = node.get("content").and_then(Value::as_array) else {
            continue;
        };
        let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
        if TEXT_BLOCKS.contains(&kind) {
            push_inline_segments(children, &mut segments);
        } else if kind != "codeBlock" {
            stack.extend(children.iter().rev());
        }
    }
    segments
}

fn push_inline_segments(children: &[Value], segments: &mut Vec<String>) {
    let mut current = String::new();
    for child in children {
        match readable_text(child) {
            Some(text) => current.push_str(text),
            None if current.is_empty() => {}
            None => segments.push(std::mem::take(&mut current)),
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
}

/// Writes every citation group of `document` as `with` writes it, in place: a group
/// whose text runs over several text nodes (a mark in the middle of it) is written in
/// the first of them and taken out of the others. Code and formulas are left as they
/// are, as [`text_segments`] leaves them. Used to export a body, never to store one.
pub fn rewrite_citations(
    document: &mut impl crate::BodyDocumentMut,
    with: &mut impl FnMut(&CitationGroup) -> String,
) {
    let mut stack: Vec<&mut Value> = vec![&mut document.as_body_document_mut().0];
    while let Some(node) = stack.pop() {
        let kind = node
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        if TEXT_BLOCKS.contains(&kind.as_str()) {
            rewrite_inline(children, with);
        } else if kind != "codeBlock" {
            stack.extend(children.iter_mut());
        }
    }
}

/// Rewrites the groups of each run of readable text nodes of `children`.
fn rewrite_inline(children: &mut Vec<Value>, with: &mut impl FnMut(&CitationGroup) -> String) {
    let mut start = 0;
    while start < children.len() {
        if readable_text(&children[start]).is_none() {
            start += 1;
            continue;
        }
        let end = (start..children.len())
            .find(|at| readable_text(&children[*at]).is_none())
            .unwrap_or(children.len());
        rewrite_run(&mut children[start..end], with);
        start = end;
    }
    children.retain(|child| readable_text(child).is_none_or(|text| !text.is_empty()));
}

/// Rewrites the groups of `run`, text nodes whose texts are read as one.
fn rewrite_run(run: &mut [Value], with: &mut impl FnMut(&CitationGroup) -> String) {
    let texts: Vec<String> = run
        .iter()
        .map(|node| readable_text(node).unwrap_or_default().to_owned())
        .collect();
    let joined = texts.concat();
    let groups = find_citations(&joined);
    if groups.is_empty() {
        return;
    }
    let mut outputs: Vec<String> = vec![String::new(); run.len()];
    let mut node_start = 0;
    let mut next = groups.iter().peekable();
    for (index, text) in texts.iter().enumerate() {
        let node_end = node_start + text.len();
        let mut at = node_start;
        while at < node_end {
            match next.peek() {
                Some(group) if group.start < node_end && group.end > at => {
                    if group.start >= at {
                        outputs[index].push_str(&joined[at..group.start]);
                        outputs[index].push_str(&with(group));
                    }
                    at = group.end.min(node_end);
                    if group.end <= node_end {
                        next.next();
                    }
                }
                _ => {
                    outputs[index].push_str(&joined[at..node_end]);
                    at = node_end;
                }
            }
        }
        node_start = node_end;
    }
    for (node, text) in run.iter_mut().zip(outputs) {
        if let Some(object) = node.as_object_mut() {
            object.insert("text".to_owned(), Value::String(text));
        }
    }
}

/// The text of an inline node a citation may be written in: a text node without the
/// code mark.
fn readable_text(node: &Value) -> Option<&str> {
    if node.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    let coded = node
        .get("marks")
        .and_then(Value::as_array)
        .is_some_and(|marks| {
            marks
                .iter()
                .any(|mark| mark.get("type").and_then(Value::as_str) == Some("code"))
        });
    if coded {
        return None;
    }
    node.get("text").and_then(Value::as_str)
}

fn parse_items(inner: &str) -> Option<Vec<CiteItem>> {
    let parts: Vec<&str> = inner.split(';').collect();
    if parts.len() > MAX_GROUP_ITEMS {
        return None;
    }
    parts.into_iter().map(parse_item).collect()
}

fn parse_item(part: &str) -> Option<CiteItem> {
    let rest = part.trim().strip_prefix('@')?;
    let (raw_key, locator) = match rest.split_once(',') {
        Some((key, locator)) => (key, Some(locator.trim())),
        None => (rest, None),
    };
    let key: Citekey = raw_key.parse().ok()?;
    let locator = match locator {
        None => None,
        Some(text) if is_locator(text) => Some(text.to_owned()),
        Some(_) => return None,
    };
    Some(CiteItem { key, locator })
}

fn is_locator(text: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= MAX_LOCATOR_CHARS
        && !text
            .chars()
            .any(|c| matches!(c, '@' | '[' | ']') || c.is_control())
}

#[cfg(test)]
mod tests;
