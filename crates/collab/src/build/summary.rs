//! Zero-allocation canonical stored-form [`BlockCache`] prefill from a [`fvoci_model::Body`].
//! Validates every node, attribute, mark, table grid, and limit against [`fvoci_model::Body::parse`]
//! in one `O(N)` pass; returns `None` outside the allowlist so callers fall back cleanly.

use std::collections::HashSet;

use fvoci_model::{BODY_MAX_DEPTH, TableGrid};
use serde_json::{Map, Value};
use yrs::ID;

use crate::block_cache::{BlockCache, BlockEntry, BlockSummary, EmbedCounts};
use crate::schema;

mod attrs;
mod marks;
mod spec;

use attrs::{AttrsCheck, check_attrs_match, count_element_attrs};
use marks::{CanonicalMark, canonical_mark_bytes, extract_canonical_marks};
use spec::{DETAILS_PARTS, DOCUMENT_BLOCKS, node_spec};

const EMPTY_PARAGRAPH_BYTES: usize = r#"{"type":"paragraph"}"#.len();
const ELEMENT_SHELL_BYTES: usize = r#"{"type":""}"#.len();
const ATTRS_FIELD_OVERHEAD: usize = r#","attrs":{}"#.len();
const CONTENT_FIELD_OVERHEAD: usize = r#","content":[]"#.len();
const TEXT_SHELL_BYTES: usize = r#"{"text":"","type":"text"}"#.len();
const MARKS_FIELD_OVERHEAD: usize = r#""marks":[],"#.len();
const PLAIN_MARK_SHELL_BYTES: usize = r#"{"type":""}"#.len();

const NODE_MEMBERS: [&str; 5] = ["type", "attrs", "content", "marks", "text"];
const MARK_MEMBERS: [&str; 2] = ["type", "attrs"];
const LATEX_MAX: usize = 4000;

/// Builds a prefilled [`BlockCache`] for `document` paired with its newly emitted root
/// element [`ID`]s (in forward document order).
///
/// Returns `None` if `document` fails any allowlist rule or exceeds whole-document limits.
pub(super) fn prefill_block_cache(document: &Value, ids: &[ID]) -> Option<BlockCache> {
    let blocks = validate_root_document(document)?;
    if blocks.len() != ids.len() {
        return None;
    }
    if blocks.is_empty() {
        return Some(BlockCache::new());
    }
    let mut cache = BlockCache::new();
    for (node, &id) in blocks.iter().zip(ids) {
        let entry = canonical_block_entry(node)?;
        cache.upsert(id, entry);
    }
    cache.check_whole_limits().ok()?;
    Some(cache)
}

/// Checks root `"doc"` node framing and returns its top-level content slice.
fn validate_root_document(document: &Value) -> Option<&[Value]> {
    let members = document.as_object()?;
    check_node_members(members)?;
    if members.get("type").and_then(Value::as_str) != Some("doc")
        || members.contains_key("text")
        || members.contains_key("marks")
    {
        return None;
    }
    if matches!(
        check_attrs_match(members.get("attrs"), &[]),
        AttrsCheck::Invalid
    ) {
        return None;
    }
    match members.get("content") {
        None => Some(&[]),
        Some(Value::Array(blocks)) => Some(blocks.as_slice()),
        Some(_) => None,
    }
}

/// Computes the exact canonical [`BlockEntry`] of one validated top-level block at depth 2.
fn canonical_block_entry(node: &Value) -> Option<BlockEntry> {
    let kind = node.get("type")?.as_str()?;
    let mut files = FileCollector::default();
    let (nodes, bytes) = count_element(node, 2, DOCUMENT_BLOCKS, &mut files)?;
    let is_empty_paragraph = kind == "paragraph" && nodes == 1 && bytes == EMPTY_PARAGRAPH_BYTES;
    let summary = BlockSummary {
        nodes: u32::try_from(nodes).ok()?,
        json_bytes: u32::try_from(bytes).ok()?,
        is_empty_paragraph,
        has_empty_row_text: false,
        embeds: files.embeds,
    };
    Some(BlockEntry {
        summary,
        file_ids: files.into_boxed_slice(),
    })
}

/// Collects deduplicated document-order `fileId`s and wide embed counts.
#[derive(Default)]
struct FileCollector<'a> {
    ids: Vec<String>,
    seen: HashSet<&'a str>,
    embeds: EmbedCounts,
}

impl<'a> FileCollector<'a> {
    fn push(&mut self, id: &'a str) {
        if self.seen.insert(id) {
            self.ids.push(id.to_owned());
        }
    }

    fn into_boxed_slice(self) -> Box<[String]> {
        self.ids.into_boxed_slice()
    }
}

/// Validates and counts canonical stored-form `(nodes, compact_json_bytes)` for an element.
fn count_element<'a>(
    node: &'a Value,
    depth: usize,
    allowed: &[&str],
    files: &mut FileCollector<'a>,
) -> Option<(usize, usize)> {
    if depth > BODY_MAX_DEPTH {
        return None;
    }
    let members = node.as_object()?;
    check_node_members(members)?;
    let kind = members.get("type")?.as_str()?;
    if !allowed.contains(&kind) || members.contains_key("text") || members.contains_key("marks") {
        return None;
    }
    let spec = node_spec(kind)?;
    let schema_attrs = schema::node_attributes(kind)?;
    files.embeds.bump_kind(kind);
    let given_attrs = match check_attrs_match(members.get("attrs"), spec.attrs) {
        AttrsCheck::Invalid => return None,
        AttrsCheck::Absent => None,
        AttrsCheck::Present(map) => Some(map),
    };
    let (attrs_count, attrs_bytes) = count_element_attrs(kind, schema_attrs, given_attrs, files)?;
    let children = match members.get("content") {
        None => &[][..],
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(_) => return None,
    };
    if children.len() < spec.min_children
        || spec.max_children.is_some_and(|max| children.len() > max)
        || (!children.is_empty() && spec.children.is_empty())
    {
        return None;
    }
    if matches!(kind, "listItem" | "taskItem")
        && children
            .first()
            .and_then(|child| child.get("type"))
            .and_then(Value::as_str)
            != Some("paragraph")
    {
        return None;
    }
    if kind == "codeBlock" && children.iter().any(|child| child.get("marks").is_some()) {
        return None;
    }
    if kind == "details"
        && !children
            .iter()
            .map(|child| child.get("type").and_then(Value::as_str))
            .eq(DETAILS_PARTS.iter().copied().map(Some))
    {
        return None;
    }
    let (child_count, child_nodes, child_bytes) =
        count_content(children, depth + 1, spec.children, files)?;
    if kind == "table" {
        let grid = TableGrid::of(node).ok()?;
        if grid.width() == 0 || !grid.is_filled() {
            return None;
        }
    }
    let mut bytes = ELEMENT_SHELL_BYTES + kind.len();
    if attrs_count > 0 {
        bytes += ATTRS_FIELD_OVERHEAD + attrs_bytes;
    }
    if child_count > 0 {
        bytes += CONTENT_FIELD_OVERHEAD + child_bytes + (child_count - 1);
    }
    Some((1 + child_nodes, bytes))
}

fn check_node_members(members: &Map<String, Value>) -> Option<()> {
    for (name, member) in members {
        if !NODE_MEMBERS.contains(&name.as_str())
            || member.is_null()
            || (name != "content" && holds_nul(member))
        {
            return None;
        }
    }
    Some(())
}

/// Validates and counts canonical `(direct_children, total_nodes, sum_child_bytes)`.
fn count_content<'a>(
    nodes: &'a [Value],
    depth: usize,
    allowed: &[&str],
    files: &mut FileCollector<'a>,
) -> Option<(usize, usize, usize)> {
    let text_allowed = allowed.contains(&"text");
    let mut direct_children = 0_usize;
    let mut total_nodes = 0_usize;
    let mut sum_bytes = 0_usize;
    let mut i = 0_usize;
    while i < nodes.len() {
        if text_allowed && nodes[i].get("type").and_then(Value::as_str) == Some("text") {
            let start = i;
            while i < nodes.len() && nodes[i].get("type").and_then(Value::as_str) == Some("text") {
                i += 1;
            }
            let (runs, run_bytes) = count_text_stretch(&nodes[start..i], depth)?;
            direct_children += runs;
            total_nodes += runs;
            sum_bytes += run_bytes;
        } else {
            let (n, b) = count_element(&nodes[i], depth, allowed, files)?;
            direct_children += 1;
            total_nodes += n;
            sum_bytes += b;
            i += 1;
        }
    }
    Some((direct_children, total_nodes, sum_bytes))
}

/// Validates and counts canonical `(coalesced_runs, sum_run_bytes)` for a text stretch.
fn count_text_stretch(nodes: &[Value], depth: usize) -> Option<(usize, usize)> {
    if depth > BODY_MAX_DEPTH {
        return None;
    }
    let mut prev_marks: Vec<CanonicalMark<'_>> = Vec::new();
    let mut curr_marks: Vec<CanonicalMark<'_>> = Vec::new();
    let mut has_prev = false;
    let mut runs = 0_usize;
    let mut total_bytes = 0_usize;

    for node in nodes {
        let letters = validate_text_node(node, &mut curr_marks)?;
        let inner_len = json_str_inner_len(letters);
        if has_prev && curr_marks == prev_marks {
            total_bytes += inner_len;
        } else {
            runs += 1;
            let mut run_bytes = TEXT_SHELL_BYTES + inner_len;
            if !curr_marks.is_empty() {
                run_bytes += MARKS_FIELD_OVERHEAD + (curr_marks.len() - 1);
                for mark in &curr_marks {
                    run_bytes += canonical_mark_bytes(mark);
                }
            }
            total_bytes += run_bytes;
            let reuse = std::mem::replace(&mut prev_marks, std::mem::take(&mut curr_marks));
            curr_marks = reuse;
            has_prev = true;
        }
    }
    Some((runs, total_bytes))
}

fn validate_text_node<'a>(
    node: &'a Value,
    out_marks: &mut Vec<CanonicalMark<'a>>,
) -> Option<&'a str> {
    let members = node.as_object()?;
    check_node_members(members)?;
    if matches!(
        check_attrs_match(members.get("attrs"), &[]),
        AttrsCheck::Invalid
    ) {
        return None;
    }
    if let Some(content) = members.get("content") {
        let arr = content.as_array()?;
        if !arr.is_empty() {
            return None;
        }
    }
    let letters = members.get("text")?.as_str()?;
    if letters.is_empty() {
        return None;
    }
    extract_canonical_marks(members.get("marks"), out_marks)?;
    Some(letters)
}

fn holds_nul(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(holds_nul),
        Value::Object(members) => members
            .iter()
            .any(|(name, member)| name.contains('\0') || holds_nul(member)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn int_json_len(value: i64) -> usize {
    let mut digits = 1_usize;
    let mut n = value.unsigned_abs();
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits + usize::from(value < 0)
}

fn json_str_len(s: &str) -> usize {
    json_str_inner_len(s) + 2
}

fn json_str_inner_len(s: &str) -> usize {
    if s.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\') {
        return s.len();
    }
    let mut count = 0_usize;
    for b in s.bytes() {
        count += match b {
            b'"' | b'\\' | 0x08 | 0x0c | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    count
}

#[cfg(test)]
mod tests;
