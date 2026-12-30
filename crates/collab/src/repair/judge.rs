//! Single-pass, zero-clone node-level allowlist judgment for [`super::Survey`].
//! Judges each non-table node one level at a time by [`fvoci_model::node_rule`],
//! [`fvoci_model::check_node_attributes`], and [`fvoci_model::check_text_node`]. Tables
//! continue to be surveyed and mended whole via [`fvoci_model::TableGrid`].

use std::collections::HashSet;

use fvoci_model::{
    BODY_MAX_BYTES, BODY_MAX_DEPTH, BODY_MAX_NODES, BodyError, BodyNode, NodeRule,
    TABLE_MAX_COLUMNS, check_node_attributes, check_text_node, node_rule,
};
use serde_json::Value;

use crate::block_cache::EmbedCounts;
use crate::project::json_size_of;
use crate::schema::Place;

/// Compact JSON byte length of `,"content":[]` added when a non-empty `content` array is
/// inserted into an element JSON object that already has `"type"`.
pub(super) const CONTENT_FIELD_OVERHEAD: usize = r#","content":[]"#.len();

/// Compact JSON wrapper byte length for `Place::Block` (`{"content":[],"type":"doc"}`).
pub(super) const BLOCK_WRAPPER_BYTES: usize = r#"{"content":[],"type":"doc"}"#.len();

const LINE_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"paragraph"}],"type":"doc"}"#.len();
const LIST_ENTRY_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"bulletList"}],"type":"doc"}"#.len();
const TASK_ENTRY_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"taskList"}],"type":"doc"}"#.len();
const TABLE_ROW_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"table"}],"type":"doc"}"#.len();
const DETAILS_PART_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"details"}],"type":"doc"}"#.len();
const COLUMN_ITEM_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[],"type":"columnList"}],"type":"doc"}"#.len();
const TABLE_CELL_WRAPPER_BYTES: usize =
    r#"{"content":[{"content":[{"content":[],"type":"tableRow"}],"type":"table"}],"type":"doc"}"#
        .len();
pub(super) const TABLE_CELL_SHELL_BYTES: usize = r#"{"type":"tableCell"}"#.len();
pub(super) const TABLE_HEADER_SHELL_BYTES: usize = r#"{"type":"tableHeader"}"#.len();
const EMPTY_TABLE_CELL_BYTES: usize =
    r#"{"content":[{"type":"paragraph"}],"type":"tableCell"}"#.len();

/// The rule of an allowed kind of node other than a text, with its name as the schema of
/// the editor spells it.
#[derive(Clone, Copy)]
struct KindSpec {
    name: &'static str,
    rule: NodeRule,
}

/// The rule of the kind `kind`: `None` for a text, which is judged by its runs, and for a
/// kind that is not on the allowlist.
fn kind_spec(kind: &str) -> Option<KindSpec> {
    if kind == "text" {
        return None;
    }
    let (name, _) = crate::schema::NODES
        .iter()
        .find(|(name, _)| *name == kind)?;
    Some(KindSpec {
        name,
        rule: node_rule(kind)?,
    })
}

/// Summary of one surviving JSON child inside a parent element.
#[derive(Debug, Clone)]
pub(super) struct ChildSlot {
    pub(super) kind: &'static str,
    pub(super) nodes: usize,
    pub(super) height: usize,
    pub(super) json_bytes: usize,
    pub(super) has_marks: bool,
}

/// Validated summary of a surviving element subtree (no retained `serde_json::Value` tree).
#[derive(Debug)]
pub(super) struct NodeSummary {
    pub(super) kind: &'static str,
    pub(super) nodes: usize,
    pub(super) height: usize,
    pub(super) json_bytes: usize,
    pub(super) is_empty_paragraph: bool,
    pub(super) file_ids: Vec<String>,
    /// Wide embeds in the subtree, the element itself counted.
    pub(super) embeds: EmbedCounts,
}

/// One validated text run from `read::text_nodes`, ready to append into [`ContentAccum`].
#[derive(Debug)]
pub(super) struct TextRun {
    /// Exact compact JSON byte length of the full `{"type":"text",...}` node.
    full_json_bytes: usize,
    /// Exact compact JSON byte length of the escaped `text` content (excluding outer `"`).
    text_content_bytes: usize,
    /// `Some(marks_value)` if marked, `None` if unmarked.
    marks: Option<Value>,
}

/// Whether the immediately preceding child in [`ContentAccum`] was a `text` node, and if
/// so, its optional `marks` value for adjacent-text merge detection.
#[derive(Debug, Default)]
enum TrailingText {
    #[default]
    NotText,
    Text(Option<Value>),
}

/// Surviving children of one parent, mirroring `read::Content` adjacent text merging in
/// `O(1)` memory per text merge without retaining a `serde_json::Value` tree.
#[derive(Debug, Default)]
pub(super) struct ContentAccum {
    pub(super) children: Vec<ChildSlot>,
    trailing_text: TrailingText,
    /// Referenced `fileId`s from `image`/`file` nodes below this parent (document order).
    pub(super) file_ids: Vec<String>,
    /// Wide embeds below this parent.
    pub(super) embeds: EmbedCounts,
}

impl ContentAccum {
    pub(super) fn push_element(&mut self, summary: NodeSummary) {
        self.trailing_text = TrailingText::NotText;
        self.children.push(ChildSlot {
            kind: summary.kind,
            nodes: summary.nodes,
            height: summary.height,
            json_bytes: summary.json_bytes,
            has_marks: false,
        });
        if !summary.file_ids.is_empty() {
            self.file_ids.extend(summary.file_ids);
        }
        self.embeds.add_assign(summary.embeds);
    }

    pub(super) fn push_text_runs(&mut self, runs: Vec<TextRun>) {
        for run in runs {
            if let TrailingText::Text(prev_marks) = &self.trailing_text
                && *prev_marks == run.marks
                && let Some(last) = self.children.last_mut()
            {
                last.json_bytes = last.json_bytes.saturating_add(run.text_content_bytes);
                continue;
            }
            let has_marks = run.marks.is_some();
            self.children.push(ChildSlot {
                kind: "text",
                nodes: 1,
                height: 1,
                json_bytes: run.full_json_bytes,
                has_marks,
            });
            self.trailing_text = TrailingText::Text(run.marks);
        }
    }

    /// Deduplicates `file_ids` preserving first-appearance document order.
    pub(super) fn dedup_file_ids(self) -> Vec<String> {
        dedup_strings(self.file_ids)
    }
}

/// Deduplicates `ids` preserving first-appearance document order (zero hash allocation
/// for 0 or 1 items).
pub(super) fn dedup_strings(mut ids: Vec<String>) -> Vec<String> {
    if ids.len() <= 1 {
        return ids;
    }
    let mut seen: HashSet<String> = HashSet::with_capacity(ids.len());
    ids.retain(|id| seen.insert(id.clone()));
    ids
}

/// Judges the runs of one `XmlText` in order, each by the allowlist's rule for a text
/// ([`check_text_node`]): the `XmlText` goes at the first run that fails, and a run that
/// passes but could not stand in a paragraph of a document by itself refuses the update,
/// as `Body::parse` of the runs one by one would.
pub(super) fn judge_text_nodes(nodes: Vec<Value>) -> Result<Option<Vec<TextRun>>, BodyError> {
    let mut runs = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut node = BodyNode(node);
        if check_text_node(&node).is_err() {
            return Ok(None);
        }
        let full_json_bytes = json_size_of(&node.0);
        if LINE_WRAPPER_BYTES.saturating_add(full_json_bytes) > BODY_MAX_BYTES {
            return Err(BodyError::TooLarge);
        }
        let text = node.0.get("text");
        let text_content_bytes = text.map_or(0, |t| json_size_of(t).saturating_sub(2));
        let marks = node.0.as_object_mut().and_then(|m| m.remove("marks"));
        runs.push(TextRun {
            full_json_bytes,
            text_content_bytes,
            marks,
        });
    }
    Ok(Some(runs))
}

/// Validates a single non-table element's shell (type, place, and attributes) and its
/// direct surviving children without cloning any child JSON subtree.
///
/// Returns `Ok(None)` if the element fails allowlist validation (and should be deleted),
/// or `Err(limit)` if the element alone exceeds a depth, node, or byte limit.
pub(super) fn judge_element(
    tag: &str,
    place: Place,
    shell: &Value,
    below: ContentAccum,
) -> Result<Option<NodeSummary>, BodyError> {
    let Some(spec) = kind_spec(tag) else {
        return Ok(None);
    };
    if !allowed_in_place(spec.name, place) {
        return Ok(None);
    }
    let shell_bytes = if place == Place::TableCell {
        if spec.name == "tableHeader" {
            TABLE_HEADER_SHELL_BYTES
        } else {
            TABLE_CELL_SHELL_BYTES
        }
    } else {
        json_size_of(shell)
    };
    let own_file_id = extract_file_id(spec.name, shell);

    if spec.rule.has_attributes && !shell_attributes_pass(spec.name, place, shell) {
        return Ok(None);
    }
    if !check_structural_rules(spec, &below.children) {
        return Ok(None);
    }
    let Some((subtree_nodes, max_child_height, children_json_bytes)) =
        check_children_and_limits(spec, place, &below.children)?
    else {
        return Ok(None);
    };

    let node_json_bytes = if below.children.is_empty() {
        shell_bytes
    } else {
        shell_bytes
            .saturating_add(CONTENT_FIELD_OVERHEAD)
            .saturating_add(children_json_bytes)
            .saturating_add(below.children.len() - 1)
    };
    let is_empty_paragraph = spec.name == "paragraph" && below.children.is_empty();
    let (_, _, wrapper_bytes) = wrapper_metrics(place);
    if !(place == Place::Block && is_empty_paragraph) {
        let checked_bytes = if place == Place::TableRow && below.children.is_empty() {
            wrapper_bytes
                .saturating_add(node_json_bytes)
                .saturating_add(CONTENT_FIELD_OVERHEAD)
                .saturating_add(EMPTY_TABLE_CELL_BYTES)
        } else {
            wrapper_bytes.saturating_add(node_json_bytes)
        };
        if checked_bytes > BODY_MAX_BYTES {
            return Err(BodyError::TooLarge);
        }
    }

    let mut embeds = below.embeds;
    embeds.bump_kind(spec.name);
    let mut file_ids = below.dedup_file_ids();
    if let Some(id) = own_file_id {
        file_ids.insert(0, id);
    }
    Ok(Some(NodeSummary {
        kind: spec.name,
        nodes: subtree_nodes,
        height: 1 + max_child_height,
        json_bytes: node_json_bytes,
        is_empty_paragraph,
        file_ids,
        embeds,
    }))
}

fn check_structural_rules(spec: KindSpec, children: &[ChildSlot]) -> bool {
    let max_children = spec.rule.max_children.unwrap_or(usize::MAX);
    if !(spec.rule.min_children..=max_children).contains(&children.len())
        || (!children.is_empty() && spec.rule.children.is_empty())
    {
        return false;
    }
    if matches!(spec.name, "listItem" | "taskItem")
        && children.first().map(|child| child.kind) != Some("paragraph")
    {
        return false;
    }
    // A toggle holds its two parts, in the order its rule names them, and nothing else.
    if spec.name == "details"
        && !children
            .iter()
            .map(|child| child.kind)
            .eq(spec.rule.children.iter().copied())
    {
        return false;
    }
    if spec.name == "codeBlock" && children.iter().any(|child| child.has_marks) {
        return false;
    }
    true
}

fn check_children_and_limits(
    spec: KindSpec,
    place: Place,
    children: &[ChildSlot],
) -> Result<Option<(usize, usize, usize)>, BodyError> {
    let (wrapper_nodes, wrapper_depth, _) = wrapper_metrics(place);
    let mut nodes = wrapper_nodes + 1;
    let node_depth = wrapper_depth + 1;
    if nodes > BODY_MAX_NODES {
        return Err(BodyError::TooManyNodes);
    }
    if node_depth > BODY_MAX_DEPTH {
        return Err(BodyError::TooDeep);
    }
    let mut max_child_height = 0_usize;
    let mut children_json_bytes = 0_usize;
    for child in children {
        nodes = nodes.saturating_add(1);
        if nodes > BODY_MAX_NODES {
            return Err(BodyError::TooManyNodes);
        }
        if node_depth + 1 > BODY_MAX_DEPTH {
            return Err(BodyError::TooDeep);
        }
        if !spec.rule.children.contains(&child.kind) {
            return Ok(None);
        }
        // Subtree-summary check: checks total nodes of this child before its max height.
        // If one child simultaneously exceeds both `BODY_MAX_NODES` and `BODY_MAX_DEPTH`
        // under its wrapper, this reports `TooManyNodes` (both map to `Refusal::BodyTooLarge`).
        nodes = nodes.saturating_add(child.nodes - 1);
        if nodes > BODY_MAX_NODES {
            return Err(BodyError::TooManyNodes);
        }
        if node_depth + child.height > BODY_MAX_DEPTH {
            return Err(BodyError::TooDeep);
        }
        max_child_height = max_child_height.max(child.height);
        children_json_bytes = children_json_bytes.saturating_add(child.json_bytes);
    }
    // `passes` validates a standalone `tableRow` inside a 1-row table (`TableGrid::of`),
    // which rejects rows wider than `TABLE_MAX_COLUMNS` with `TableTooLarge`.
    if spec.name == "tableRow" && children.len() > usize::from(TABLE_MAX_COLUMNS) {
        return Err(BodyError::TableTooLarge {
            path: String::new(),
        });
    }
    Ok(Some((
        nodes - wrapper_nodes,
        max_child_height,
        children_json_bytes,
    )))
}

/// Checks whether a validated [`NodeSummary`] is allowed as a top-level document block
/// (`Place::Block`), without cloning or re-walking its subtree.
pub(super) fn is_valid_root_block(summary: &NodeSummary) -> bool {
    allowed_in_place(summary.kind, Place::Block)
}

/// Whether the attributes of a shell of the kind `name` pass the allowlist where it stands.
fn shell_attributes_pass(name: &str, place: Place, shell: &Value) -> bool {
    let ok = |a| check_node_attributes(name, a).is_ok();
    matches!(
        place,
        Place::DetailsPart | Place::ColumnItem | Place::TableCell
    ) || (shell.get("attrs").is_none() && ok(None))
        || matches!(shell.get("attrs"), Some(Value::Object(a)) if ok(Some(a)))
}

/// Whether a node of the kind `kind` may stand in `place`.
fn allowed_in_place(kind: &str, place: Place) -> bool {
    let holder = match place {
        Place::Document => return kind == "doc",
        Place::Block => "doc",
        Place::Line => "paragraph",
        Place::ListEntry => "bulletList",
        Place::TaskEntry => "taskList",
        Place::TableRow => "table",
        Place::TableCell => "tableRow",
        Place::DetailsPart => "details",
        Place::ColumnItem => "columnList",
    };
    node_rule(holder).is_some_and(|rule| rule.children.contains(&kind))
}

fn wrapper_metrics(place: Place) -> (usize, usize, usize) {
    match place {
        Place::Document => (0, 0, 0),
        Place::Block => (1, 1, BLOCK_WRAPPER_BYTES),
        Place::Line => (2, 2, LINE_WRAPPER_BYTES),
        Place::ListEntry => (2, 2, LIST_ENTRY_WRAPPER_BYTES),
        Place::TaskEntry => (2, 2, TASK_ENTRY_WRAPPER_BYTES),
        Place::TableRow => (2, 2, TABLE_ROW_WRAPPER_BYTES),
        Place::TableCell => (3, 3, TABLE_CELL_WRAPPER_BYTES),
        Place::DetailsPart => (2, 2, DETAILS_PART_WRAPPER_BYTES),
        Place::ColumnItem => (2, 2, COLUMN_ITEM_WRAPPER_BYTES),
    }
}

fn extract_file_id(kind: &str, shell: &Value) -> Option<String> {
    if !matches!(kind, "image" | "file") {
        return None;
    }
    shell
        .get("attrs")?
        .get("fileId")?
        .as_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
