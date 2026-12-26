//! `ProseMirror` JSON node builders and allowlist-aligned helper functions for Markdown conversion.

pub(crate) use fvoci_model::is_allowed_href;
use fvoci_model::{BODY_MAX_BYTES, Body, BodyError, BodyNode};
use pulldown_cmark::HeadingLevel;
use serde_json::{Map, Value, json};

use super::bundle::has_url_scheme;
use super::summary::ImportWarningCode;
use crate::error::{AppError, Reason};

/// Cumulative maximum `ProseMirror` nodes across all converted bodies of one external
/// import (`Trello` or `Notion`) to bound peak `StagedArchive` heap usage.
pub(crate) const IMPORT_BODY_NODES: usize = 1_000_000;

/// Tracks cumulative `ProseMirror` node count across all bodies built during a single
/// external import.
#[derive(Debug)]
pub(crate) struct BodyBudget {
    used: usize,
    limit: usize,
}

impl Default for BodyBudget {
    fn default() -> Self {
        Self {
            used: 0,
            limit: IMPORT_BODY_NODES,
        }
    }
}

impl BodyBudget {
    /// Creates a budget with a custom node cap for unit testing.
    #[cfg(test)]
    pub(crate) fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    /// Charges `body`'s total node count against the configured limit, refusing with
    /// `413` (`Reason::ArchiveTooLarge`) immediately once exceeded.
    pub(crate) fn charge(&mut self, body: Option<&Body>) -> Result<(), AppError> {
        let Some(body) = body else {
            return Ok(());
        };
        self.charge_count(body.node_count())
    }

    /// Charges the nodes of `nodes` and all they hold, plus `framing` nodes the caller
    /// adds around them, as they are made: before they are kept with others.
    pub(crate) fn charge_nodes(
        &mut self,
        nodes: &[BodyNode],
        framing: usize,
    ) -> Result<(), AppError> {
        self.charge_count(node_count(nodes).saturating_add(framing))
    }

    fn charge_count(&mut self, count: usize) -> Result<(), AppError> {
        self.used = self.used.saturating_add(count);
        if self.used > self.limit {
            let max_nodes = self.limit;
            let limit = u64::try_from(max_nodes).unwrap_or(u64::MAX);
            return Err(AppError::too_large(
                format_args!("imported bodies exceed cumulative maximum of {max_nodes} nodes"),
                limit,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        Ok(())
    }
}

/// The nodes of `nodes` and all they hold, as `Body::node_count` counts them.
pub(crate) fn node_count(nodes: &[BodyNode]) -> usize {
    let mut count = 0_usize;
    let mut pending: Vec<&Value> = nodes.iter().map(|node| &node.0).collect();
    while let Some(node) = pending.pop() {
        count = count.saturating_add(1);
        if let Some(children) = node.get("content").and_then(Value::as_array) {
            pending.extend(children);
        }
    }
    count
}

/// Whether the converted body belongs to a document (card/page) or a comment.
///
/// Comments may not contain `file` blocks (`BlockError::FileBlockInComment`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyContext {
    /// Card or wiki page body (all document blocks allowed).
    Document,
    /// Comment body (`file` blocks are emitted as plain links/text instead).
    Comment,
}

/// Resolution result for a Markdown link or image target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedTarget {
    /// A local image inside the uploaded bundle (`fileId` placeholder).
    LocalImage { file_id: String },
    /// A local non-image file inside the uploaded bundle (`fileId` placeholder).
    LocalFile { file_id: String },
    /// An internal link to another imported block (valid `UUIDv7` block ID).
    InternalReference { block_id: String },
    /// A user, mentioned (`@[name](fvoci-user://id)` in a body fvoci wrote).
    Mention { user_id: String },
    /// An external URL: NEVER fetched; preserved only as a link if allowed.
    ExternalUrl,
    /// A relative target not present in the bundle (or traversing outside it).
    MissingLocal,
}

/// Resolves Markdown link and image targets against the uploaded bundle.
pub(crate) trait AssetResolver {
    /// Resolves an image destination (`![alt](dest)`).
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget;

    /// Resolves a link destination (`[label](dest)`).
    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget;

    /// Resolves an Obsidian/Markdown wikilink (`[[Page Title]]` / `[[Page Title|Alias]]`).
    fn resolve_wikilink(&mut self, dest: &str) -> ResolvedTarget {
        self.resolve_link(dest)
    }
}

/// Resolver used when there are no local bundle assets (e.g. Trello JSON).
#[derive(Debug, Default)]
pub(crate) struct ExternalOnlyResolver;

impl AssetResolver for ExternalOnlyResolver {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            ResolvedTarget::ExternalUrl
        } else {
            ResolvedTarget::MissingLocal
        }
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            ResolvedTarget::ExternalUrl
        } else {
            ResolvedTarget::MissingLocal
        }
    }
}

/// Non-fatal conversion warning produced while converting Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkdownNotice {
    pub(crate) code: ImportWarningCode,
    pub(crate) reason: String,
}

/// Output of converting Markdown into block nodes.
#[derive(Debug, Default)]
pub(crate) struct MarkdownBlocks {
    pub(crate) nodes: Vec<BodyNode>,
    pub(crate) notices: Vec<MarkdownNotice>,
}

/// Maximum UTF-16 code units allowed in an `image` node's `alt` attribute (`allowlist.rs`).
const IMAGE_ALT_MAX_UTF16: usize = 1000;

/// An inline element collected inside a paragraph, heading, link, or table cell.
#[derive(Debug, Clone)]
pub(crate) enum InlineItem {
    /// A `ProseMirror` inline node (`text`, `hardBreak`, `reference`).
    Node(BodyNode),
    /// A block node (`image` or `file`) that must split out of its enclosing paragraph.
    BlockBreak(BodyNode),
}

/// Wraps block nodes into a validated [`Body`], returning `None` if empty.
///
/// # Errors
///
/// Returns a 413 error if the serialized body exceeds `BODY_MAX_BYTES`, or a 400 error
/// for any other [`BodyError`].
pub(crate) fn blocks_to_body(nodes: Vec<BodyNode>) -> Result<Option<Body>, AppError> {
    if nodes.is_empty() {
        return Ok(None);
    }
    let raw: Vec<Value> = nodes.into_iter().map(|node| node.0).collect();
    let mut doc = Map::with_capacity(2);
    doc.insert("type".to_owned(), Value::String("doc".to_owned()));
    doc.insert("content".to_owned(), Value::Array(raw));
    Body::parse(Value::Object(doc)).map_err(|error| match error {
        BodyError::TooLarge => {
            AppError::too_large(error, u64::try_from(BODY_MAX_BYTES).unwrap_or(u64::MAX))
        }
        other => AppError::bad_request(other),
    })
}

/// Builds a simple plain-text paragraph node.
#[must_use]
pub(crate) fn text_paragraph(text: &str) -> BodyNode {
    BodyNode(if text.is_empty() {
        json!({"type": "paragraph"})
    } else {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
    })
}

/// Builds a heading node of `level` (clamped to 1..=3) with plain text.
#[must_use]
pub(crate) fn text_heading(level: u8, text: &str) -> BodyNode {
    let clamped = level.clamp(1, 3);
    BodyNode(if text.is_empty() {
        json!({"type": "heading", "attrs": {"level": clamped}})
    } else {
        json!({
            "type": "heading",
            "attrs": {"level": clamped},
            "content": [{"type": "text", "text": text}],
        })
    })
}

/// Builds a text node with a validated `link` mark if `href` is allowed, or plain text.
#[must_use]
pub(crate) fn linked_text_node(label: &str, href: &str) -> (BodyNode, bool) {
    let shown = if label.is_empty() { href } else { label };
    if is_allowed_href(href) {
        (
            BodyNode(json!({
                "type": "text",
                "text": shown,
                "marks": [{"type": "link", "attrs": {"href": href}}],
            })),
            true,
        )
    } else {
        (BodyNode(json!({"type": "text", "text": shown})), false)
    }
}

pub(crate) fn is_valid_language(text: &str) -> bool {
    (1..=40).contains(&text.len())
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '#' | '.' | '_' | '-'))
}

pub(crate) fn heading_level_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Builds a `text` node with active formatting marks in deterministic order (`bold`,
/// `italic`, `strike`) in O(1).
/// The marks Markdown gives a text, in the order a text has them.
pub(crate) const MARK_NAMES: [&str; 3] = ["bold", "italic", "strike"];

pub(crate) fn text_node_with_marks(text: &str, counts: [usize; 3]) -> BodyNode {
    let mut marks = Vec::new();
    for (count, name) in counts.into_iter().zip(MARK_NAMES) {
        if count > 0 {
            marks.push(json!({"type": name}));
        }
    }
    BodyNode(if marks.is_empty() {
        json!({"type": "text", "text": text})
    } else {
        json!({"type": "text", "text": text, "marks": marks})
    })
}

pub(crate) fn image_node(file_id: &str, alt: &str) -> BodyNode {
    let mut attrs = Map::new();
    attrs.insert("fileId".to_owned(), Value::String(file_id.to_owned()));
    let alt_trimmed = truncate_utf16(alt.trim(), IMAGE_ALT_MAX_UTF16);
    if !alt_trimmed.is_empty() {
        attrs.insert("alt".to_owned(), Value::String(alt_trimmed));
    }
    BodyNode(json!({"type": "image", "attrs": attrs}))
}

fn truncate_utf16(text: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in text.chars() {
        let len = ch.len_utf16();
        if units + len > max_units {
            break;
        }
        out.push(ch);
        units += len;
    }
    out
}

pub(crate) fn apply_link_mark(item: InlineItem, href: &str) -> InlineItem {
    let InlineItem::Node(mut node) = item else {
        return item;
    };
    if node.0.get("type").and_then(Value::as_str) != Some("text") {
        return InlineItem::Node(node);
    }
    let Some(obj) = node.0.as_object_mut() else {
        return InlineItem::Node(node);
    };
    let marks = obj
        .entry("marks")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(list) = marks.as_array_mut() {
        let has_code_or_link = list.iter().any(|existing| {
            matches!(
                existing.get("type").and_then(Value::as_str),
                Some("code" | "link")
            )
        });
        if !has_code_or_link {
            list.push(json!({"type": "link", "attrs": {"href": href}}));
        }
    }
    InlineItem::Node(node)
}

pub(crate) fn partition_inlines(inlines: Vec<InlineItem>) -> (Vec<BodyNode>, Vec<BodyNode>) {
    let mut nodes = Vec::new();
    let mut blocks = Vec::new();
    for item in inlines {
        match item {
            InlineItem::Node(node) => nodes.push(node),
            InlineItem::BlockBreak(block) => blocks.push(block),
        }
    }
    (nodes, blocks)
}

pub(crate) fn collect_plain_text(inlines: &[InlineItem]) -> String {
    let mut out = String::new();
    for item in inlines {
        if let InlineItem::Node(node) = item
            && let Some(text) = node.0.get("text").and_then(Value::as_str)
        {
            out.push_str(text);
        }
    }
    out
}

pub(crate) fn prepend_prefix_to_first_paragraph(blocks: &mut [BodyNode], prefix: &str) {
    let Some(first) = blocks.first_mut().and_then(|node| node.0.as_object_mut()) else {
        return;
    };
    let mut existing: Vec<BodyNode> = first
        .remove("content")
        .and_then(|value| match value {
            Value::Array(items) => Some(items.into_iter().map(BodyNode).collect()),
            _ => None,
        })
        .unwrap_or_default();
    existing.insert(0, BodyNode(json!({"type": "text", "text": prefix})));
    let merged: Vec<Value> = merge_text_nodes(existing)
        .into_iter()
        .map(|node| node.0)
        .collect();
    first.insert("content".to_owned(), Value::Array(merged));
}

/// Merges adjacent `text` nodes sharing identical `marks` in amortized O(N) time by
/// appending into the previous `Value::String` in place.
pub(crate) fn merge_text_nodes(nodes: Vec<BodyNode>) -> Vec<BodyNode> {
    let mut merged: Vec<BodyNode> = Vec::with_capacity(nodes.len());
    for node in nodes {
        if node.0.get("type").and_then(Value::as_str) == Some("text") {
            let text = node.0.get("text").and_then(Value::as_str).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let same_marks = merged.last().is_some_and(|prev| {
                prev.0.get("type").and_then(Value::as_str) == Some("text")
                    && prev.0.get("marks") == node.0.get("marks")
            });
            if same_marks
                && let Some(Value::String(prev_text)) = merged
                    .last_mut()
                    .and_then(|prev| prev.0.as_object_mut())
                    .and_then(|obj| obj.get_mut("text"))
            {
                prev_text.push_str(text);
                continue;
            }
        }
        merged.push(node);
    }
    merged
}
