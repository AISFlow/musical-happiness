//! The allowlist of a body: which nodes and marks a document may have, with which
//! attributes, and which node may be inside which, in the version
//! [`BODY_VERSION`](crate::body::BODY_VERSION).
//!
//! The web app's validator (`apps/web/src/lib/editor/schema.ts`) is the same list as
//! TypeScript; the shared vectors of `contracts/body-vectors.json` hold the two
//! together. Every length is counted in UTF-16 code units, as the web app counts it.

mod rules;
mod suggestion;

use std::fmt::Write as _;

use serde_json::{Map, Value};

use self::rules::{Attribute, Rule, check_attributes, optional, required};
pub(crate) use self::rules::{holds_nul, utf16_len};
pub use self::rules::{is_allowed_href, is_bookmark_url, is_file_id};
pub use self::suggestion::{is_suggested_insertion, is_suggestion_meta};
use crate::body::{
    BODY_MAX_BOARD_VIEWS, BODY_MAX_DEPTH, BODY_MAX_NODES, BODY_MAX_TRANSCLUSIONS, BodyError,
};
use crate::table_grid::{TABLE_MAX_COLUMNS, TABLE_MAX_ROWS, TableGrid};

/// The members a node may have. Any other, and any member that is `null`, is refused.
const NODE_MEMBERS: [&str; 5] = ["type", "attrs", "content", "marks", "text"];

/// The members a mark may have.
const MARK_MEMBERS: [&str; 2] = ["type", "attrs"];

/// The nodes that stand as blocks: in the document, a quote, a list entry, a cell of a
/// table, a callout, a column and what a toggle hides.
const BLOCKS: [&str; 12] = [
    "paragraph",
    "heading",
    "bulletList",
    "orderedList",
    "taskList",
    "blockquote",
    "codeBlock",
    "horizontalRule",
    "image",
    "file",
    "blockMath",
    "bookmarkCard",
];

/// The nodes that stand in the document itself and in the content of a toggle: the
/// blocks, a table, a toggle, a callout, a board view, a transclusion and a row of
/// columns (`columnList`). None of these stands anywhere else but a callout and a board
/// view in a column ([`COLUMN_BLOCKS`]), so that no table is in another: a cell holds
/// blocks, and so does a list entry in a cell, a quote and a callout; a board view or a
/// transclusion, as wide as the page, is in none of them; and no row is in another.
const DOCUMENT_BLOCKS: [&str; BLOCKS.len() + DOCUMENT_ONLY.len()] = {
    let mut nodes = [""; BLOCKS.len() + DOCUMENT_ONLY.len()];
    let mut at = 0;
    while at < nodes.len() {
        nodes[at] = if at < BLOCKS.len() {
            BLOCKS[at]
        } else {
            DOCUMENT_ONLY[at - BLOCKS.len()]
        };
        at += 1;
    }
    nodes
};

/// The nodes that stand only where [`DOCUMENT_BLOCKS`] do.
const DOCUMENT_ONLY: [&str; 6] = [
    "table",
    "details",
    "callout",
    "boardView",
    "transclusion",
    "columnList",
];

/// The nodes that stand inside one column (`columnItem`) of a [`columnList`]: [`BLOCKS`],
/// `callout`, and `boardView` (a nested `columnList`, a `table`, a `details` and a
/// `transclusion` are refused).
const COLUMN_EXTRA: [&str; 2] = ["callout", "boardView"];
const COLUMN_BLOCKS: [&str; BLOCKS.len() + COLUMN_EXTRA.len()] = {
    let mut nodes = [""; BLOCKS.len() + COLUMN_EXTRA.len()];
    let mut at = 0;
    while at < nodes.len() {
        nodes[at] = if at < BLOCKS.len() {
            BLOCKS[at]
        } else {
            COLUMN_EXTRA[at - BLOCKS.len()]
        };
        at += 1;
    }
    nodes
};

/// The children of a multi-column layout (`2` or `3` columns).
const COLUMN_PARTS: [&str; 1] = ["columnItem"];

/// The two parts of a toggle, in their order: the line it shows, and what it hides.
const DETAILS_PARTS: [&str; 2] = ["detailsSummary", "detailsContent"];

/// The tones of a callout, of which it has one. (A toggle has no attribute: whether it
/// is open is how each reader's own page shows it, so that opening one opens it for
/// nobody else and reading writes nothing.)
const CALLOUT_TONES: &[&str] = &["info", "tip", "warn", "danger"];

/// The nodes that stand inside a line.
const INLINE: &[&str] = &["text", "hardBreak", "mention", "reference", "inlineMath"];

/// The parts of a table, below it.
const TABLE_PARTS: &[&str] = &["tableRow", "tableHeader", "tableCell"];

/// The types of node a body may hold besides the document itself and the items of its
/// lists: those that stand in the document, the parts of a table, of a toggle and of a
/// multi-column row, then those that stand inside a line.
pub fn body_node_types() -> impl Iterator<Item = &'static str> {
    DOCUMENT_BLOCKS
        .iter()
        .chain(TABLE_PARTS)
        .chain(&DETAILS_PARTS)
        .chain(&COLUMN_PARTS)
        .chain(INLINE)
        .copied()
}

/// The longest source of a formula.
const LATEX_MAX: usize = 4000;

/// The longest heading a transclusion shows the part of its page below.
const TRANSCLUSION_HEADING_MAX: usize = 300;

/// A kind of node.
#[derive(Debug, Clone, Copy)]
struct NodeSpec {
    attrs: &'static [Attribute],
    /// The kinds of node allowed directly inside; empty for a leaf.
    children: &'static [&'static str],
    /// The fewest children the node has.
    min_children: usize,
    /// The most children the node has, if it has a most (a toggle's two parts).
    max_children: Option<usize>,
}

const fn node(
    attrs: &'static [Attribute],
    children: &'static [&'static str],
    min_children: usize,
) -> NodeSpec {
    NodeSpec {
        attrs,
        children,
        min_children,
        max_children: None,
    }
}

const fn bounded_node(
    attrs: &'static [Attribute],
    children: &'static [&'static str],
    min_children: usize,
    max_children: usize,
) -> NodeSpec {
    NodeSpec {
        attrs,
        children,
        min_children,
        max_children: Some(max_children),
    }
}

const HEADING: &[Attribute] = &[required("level", Rule::Integer(1, 3))];
const ORDERED_LIST: &[Attribute] = &[optional("start", Rule::Integer(0, 1_000_000_000))];
const TASK_ITEM: &[Attribute] = &[required("checked", Rule::Boolean)];
const CODE_BLOCK: &[Attribute] = &[optional("language", Rule::Language)];
const IMAGE: &[Attribute] = &[
    required("fileId", Rule::FileId),
    optional("alt", Rule::Text(1000)),
];
/// A file block names its file and nothing else: its name, size and kind are read from
/// the file's record where it is shown.
const FILE: &[Attribute] = &[required("fileId", Rule::FileId)];
/// A cell spans one column and one row unless it says more, at most a whole table: the
/// limits of `table_grid.rs`, as the rule of an integer takes them (no `From` is const).
const CELL: &[Attribute] = &[
    optional("colspan", Rule::Integer(1, 20)),
    optional("rowspan", Rule::Integer(1, 200)),
];
const _: () = assert!(
    TABLE_MAX_COLUMNS == 20 && TABLE_MAX_ROWS == 200,
    "a cell spans at most the columns and the rows of a table"
);
const MENTION: &[Attribute] = &[required("userId", Rule::Id)];
const REFERENCE: &[Attribute] = &[required("id", Rule::Id)];
const MATH: &[Attribute] = &[required("latex", Rule::NonEmptyText(LATEX_MAX))];
const LINK: &[Attribute] = &[required("href", Rule::Href)];
const INLINE_COMMENT: &[Attribute] = &[required("threadId", Rule::Id)];
const SUGGESTION: &[Attribute] = &[required("meta", Rule::SuggestionMeta)];
const CALLOUT: &[Attribute] = &[required("tone", Rule::OneOf(CALLOUT_TONES))];
/// A board view names the view of a board it shows, and nothing else: what the view
/// shows, and how, is the view's, read where the body is shown.
const BOARD_VIEW: &[Attribute] = &[required("viewId", Rule::Id)];
/// A transclusion names the card, page or unit it shows whole, as a reference does, and
/// the heading of it whose part alone it shows, if any: what is shown, and its title, are
/// read where the body is shown, for whoever reads.
const TRANSCLUSION: &[Attribute] = &[
    required("id", Rule::Id),
    optional("heading", Rule::NonEmptyText(TRANSCLUSION_HEADING_MAX)),
];
const BOOKMARK_CARD: &[Attribute] = &[
    required("url", Rule::WebUrl),
    required("domain", Rule::NonEmptyText(253)),
    required("title", Rule::NonEmptyText(240)),
    optional("description", Rule::Text(400)),
    optional("siteName", Rule::Text(120)),
];

/// The kind of node of this name, if it is on the list.
fn node_spec(name: &str) -> Option<NodeSpec> {
    const LEAF: &[&str] = &[];
    Some(match name {
        "paragraph" | "detailsSummary" => node(&[], INLINE, 0),
        "heading" => node(HEADING, INLINE, 0),
        "bulletList" => node(&[], &["listItem"], 1),
        "orderedList" => node(ORDERED_LIST, &["listItem"], 1),
        "doc" | "detailsContent" => node(&[], &DOCUMENT_BLOCKS, 1),
        "listItem" | "blockquote" => node(&[], &BLOCKS, 1),
        "details" => bounded_node(
            &[],
            &DETAILS_PARTS,
            DETAILS_PARTS.len(),
            DETAILS_PARTS.len(),
        ),
        // One column or more: two people who each add a column at once leave four.
        "columnList" => node(&[], &COLUMN_PARTS, 1),
        "columnItem" => node(&[], &COLUMN_BLOCKS, 1),
        "callout" => node(CALLOUT, &BLOCKS, 1),
        "table" => node(&[], &["tableRow"], 1),
        // A row may have no cell of its own where the cells above cover it.
        "tableRow" => node(&[], &["tableHeader", "tableCell"], 0),
        "tableHeader" | "tableCell" => node(CELL, &BLOCKS, 1),
        "taskList" => node(&[], &["taskItem"], 1),
        "taskItem" => node(TASK_ITEM, &BLOCKS, 1),
        "codeBlock" => node(CODE_BLOCK, &["text"], 0),
        "horizontalRule" | "hardBreak" | "text" => node(&[], LEAF, 0),
        "image" => node(IMAGE, LEAF, 0),
        "file" => node(FILE, LEAF, 0),
        "mention" => node(MENTION, LEAF, 0),
        "reference" => node(REFERENCE, LEAF, 0),
        "inlineMath" | "blockMath" => node(MATH, LEAF, 0),
        "boardView" => node(BOARD_VIEW, LEAF, 0),
        "transclusion" => node(TRANSCLUSION, LEAF, 0),
        "bookmarkCard" => node(BOOKMARK_CARD, LEAF, 0),
        _ => return None,
    })
}

/// The attributes of the mark of this name, if it is on the list.
fn mark_spec(name: &str) -> Option<&'static [Attribute]> {
    match name {
        "bold" | "italic" | "strike" | "code" => Some(&[]),
        "link" => Some(LINK),
        "inlineComment" => Some(INLINE_COMMENT),
        "suggestionInsert" | "suggestionDelete" => Some(SUGGESTION),
        _ => None,
    }
}

/// Checks a document against the allowlist and the limits of depth and nodes.
///
/// # Errors
///
/// Returns [`BodyError::NotADocument`] if the value is not a node of type `doc` with
/// content, and otherwise the first thing that is wrong.
pub(crate) fn check(document: &Value) -> Result<(), BodyError> {
    let has_content = document
        .get("content")
        .and_then(Value::as_array)
        .is_some_and(|content| !content.is_empty());
    if document.get("type").and_then(Value::as_str) != Some("doc") || !has_content {
        return Err(BodyError::NotADocument);
    }
    let mut walk = Walk::default();
    walk.node(document, 1, &["doc"])?;
    // Counted over the whole document, after all else: a document refused for its nodes,
    // its depth or a node is refused for that first, as the rooms of the server count.
    if walk.board_views > BODY_MAX_BOARD_VIEWS {
        return Err(BodyError::TooManyBoardViews);
    }
    if walk.transclusions > BODY_MAX_TRANSCLUSIONS {
        return Err(BodyError::TooManyTransclusions);
    }
    Ok(())
}

/// A walk over a document: how many nodes, board views and transclusions it has seen, and where it is.
#[derive(Debug, Default)]
struct Walk {
    nodes: usize,
    board_views: usize,
    transclusions: usize,
    /// The index of each node on the way down from the document.
    path: Vec<usize>,
}

impl Walk {
    /// Where the walk is, as a JSON pointer.
    fn pointer(&self) -> String {
        let mut path = String::new();
        for index in &self.path {
            // Writing to a string cannot fail.
            let _ = write!(path, "/content/{index}");
        }
        path
    }

    /// A refusal of the node the walk is at.
    fn invalid(&self, problem: &'static str) -> BodyError {
        BodyError::InvalidNode {
            path: self.pointer(),
            problem,
        }
    }

    fn node(&mut self, value: &Value, depth: usize, allowed: &[&str]) -> Result<(), BodyError> {
        self.nodes += 1;
        if self.nodes > BODY_MAX_NODES {
            return Err(BodyError::TooManyNodes);
        }
        if depth > BODY_MAX_DEPTH {
            return Err(BodyError::TooDeep);
        }
        let (name, spec, children) =
            check_alone(value, allowed).map_err(|problem| self.invalid(problem))?;
        match name {
            "boardView" => self.board_views += 1,
            "transclusion" => self.transclusions += 1,
            _ => {}
        }
        check_children(name, spec, children).map_err(|problem| self.invalid(problem))?;
        for (index, child) in children.iter().enumerate() {
            self.path.push(index);
            self.node(child, depth + 1, spec.children)?;
            self.path.pop();
        }
        if name == "table" {
            self.check_grid(value)?;
        }
        Ok(())
    }

    /// Checks that a table, whose parts are each allowed, fills its grid.
    fn check_grid(&self, table: &Value) -> Result<(), BodyError> {
        let grid = TableGrid::of(table).map_err(|_| BodyError::TableTooLarge {
            path: self.pointer(),
        })?;
        if grid.width() == 0 {
            return Err(self.invalid("table has no cell"));
        }
        if !grid.is_filled() {
            return Err(self.invalid(
                "table has a cell that spans past the table or over another, or a row narrower than the table",
            ));
        }
        Ok(())
    }
}

/// Checks one node by itself, what is inside it aside: its members, its kind and where
/// it stands (`allowed`), its attributes, and the text and the marks of a text. Gives
/// its kind, the rule of its kind and its children, for [`check_children`].
fn check_alone<'v>(
    value: &'v Value,
    allowed: &[&str],
) -> Result<(&'v str, NodeSpec, &'v [Value]), &'static str> {
    let Some(members) = value.as_object() else {
        return Err("node is not an object");
    };
    for (name, member) in members {
        if !NODE_MEMBERS.contains(&name.as_str()) {
            return Err("node has a member other than type, attrs, content, marks and text");
        }
        if member.is_null() {
            return Err("node has a member that is null");
        }
        if name != "content" && holds_nul(member) {
            return Err("node holds the character U+0000");
        }
    }
    let name = members.get("type").and_then(Value::as_str).unwrap_or("");
    let Some(spec) = node_spec(name) else {
        return Err("node type is not on the allowlist");
    };
    if !allowed.contains(&name) {
        return Err("node may not stand here");
    }
    check_attributes(members.get("attrs"), spec.attrs)?;
    if name == "text" {
        check_text(members)?;
    } else if members.contains_key("text") || members.contains_key("marks") {
        return Err("node other than text has text or marks");
    }
    let children = match members.get("content") {
        None => &[][..],
        Some(Value::Array(children)) => children.as_slice(),
        Some(_) => return Err("content is not a list"),
    };
    Ok((name, spec, children))
}

/// Checks the children of a node of the kind `name` against its rule, each by its kind
/// alone: how many it has, and which comes first or may stand in it.
fn check_children(name: &str, spec: NodeSpec, children: &[Value]) -> Result<(), &'static str> {
    if children.len() < spec.min_children {
        return Err("node has too few children");
    }
    if spec.max_children.is_some_and(|max| children.len() > max) {
        return Err("node has too many children");
    }
    if !children.is_empty() && spec.children.is_empty() {
        return Err("node may have no content");
    }
    if matches!(name, "listItem" | "taskItem")
        && children.first().and_then(|child| child.get("type")) != Some(&Value::from("paragraph"))
    {
        return Err("list item does not start with a paragraph");
    }
    if name == "codeBlock" && children.iter().any(|child| child.get("marks").is_some()) {
        return Err("text of a code block has marks");
    }
    if name == "details" && !is_details_pair(children) {
        return Err("toggle does not hold a summary and then a content");
    }
    Ok(())
}

/// The rule of a kind of node, for what judges a node once what is inside it is judged
/// (the repair of a Y document): which kinds may stand directly in it, and how few/many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct NodeRule {
    /// The kinds of node allowed directly inside; empty for a leaf.
    pub children: &'static [&'static str],
    /// The fewest children the node has.
    pub min_children: usize,
    /// Optional upper bound on direct children.
    pub max_children: Option<usize>,
    /// Whether the kind has attributes on the allowlist.
    pub has_attributes: bool,
}

/// The rule of the kind of node `name`, `None` for a kind that is not on the allowlist.
#[must_use]
pub fn node_rule(name: &str) -> Option<NodeRule> {
    node_spec(name).map(|spec| NodeRule {
        children: spec.children,
        min_children: spec.min_children,
        max_children: spec.max_children,
        has_attributes: !spec.attrs.is_empty(),
    })
}

/// Checks the attributes of a node of the kind `name` by themselves, as the check of a
/// document checks them: each on the list for the kind and allowed there, every one it
/// requires given, and no U+0000 in a name or a value.
///
/// # Errors
///
/// Returns what is wrong, as a refused document says it
/// ([`BodyError::InvalidNode`]'s problem).
pub fn check_node_attributes(name: &str, attrs: Option<&Value>) -> Result<(), &'static str> {
    let Some(spec) = node_spec(name) else {
        return Err("node type is not on the allowlist");
    };
    if attrs.is_some_and(holds_nul) {
        return Err("node holds the character U+0000");
    }
    check_attributes(attrs, spec.attrs)
}

/// Checks a text node by itself, as the check of a document checks one in a line: its
/// members, its text and its marks.
///
/// # Errors
///
/// Returns what is wrong, as a refused document says it
/// ([`BodyError::InvalidNode`]'s problem).
pub fn check_text_node(node: &Value) -> Result<(), &'static str> {
    let (name, spec, children) = check_alone(node, &["text"])?;
    check_children(name, spec, children)
}

/// Whether the children of a toggle are its two parts, in their order, and nothing else.
fn is_details_pair(children: &[Value]) -> bool {
    children.len() == DETAILS_PARTS.len()
        && children
            .iter()
            .zip(DETAILS_PARTS)
            .all(|(child, part)| child.get("type").and_then(Value::as_str) == Some(part))
}

/// Checks the text and the marks of a text node.
fn check_text(members: &Map<String, Value>) -> Result<(), &'static str> {
    if members
        .get("text")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("text is empty or not a string");
    }
    let marks = match members.get("marks") {
        None => &[][..],
        Some(Value::Array(marks)) => marks.as_slice(),
        Some(_) => return Err("marks is not a list"),
    };
    let mut seen: Vec<&str> = Vec::with_capacity(marks.len());
    for mark in marks {
        let Some(mark) = mark.as_object() else {
            return Err("mark is not an object");
        };
        if mark
            .iter()
            .any(|(name, value)| !MARK_MEMBERS.contains(&name.as_str()) || value.is_null())
        {
            return Err("mark has a member other than type and attrs, or one that is null");
        }
        let name = mark.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(specs) = mark_spec(name) else {
            return Err("mark type is not on the allowlist");
        };
        check_attributes(mark.get("attrs"), specs)?;
        if seen.contains(&name) {
            return Err("mark is given twice");
        }
        seen.push(name);
    }
    Ok(())
}

/// The words of a document without its structure, for searching: a line per paragraph,
/// heading, code block, formula block and toggle summary; empty lines left out. Mentions,
/// references, transclusions, bookmark cards and file blocks give nothing.
pub(crate) fn plain_text(document: &Value) -> String {
    let mut lines = Vec::new();
    collect_lines(document, &mut lines);
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
}

/// The text a node gives to the line it is in, pushing the lines of the blocks below.
fn collect_lines(node: &Value, lines: &mut Vec<String>) -> String {
    let latex = || node["attrs"]["latex"].as_str().unwrap_or("").to_owned();
    match node["type"].as_str().unwrap_or("") {
        "text" if is_suggested_insertion(node) => String::new(),
        "text" => node["text"].as_str().unwrap_or("").to_owned(),
        "hardBreak" => "\n".to_owned(),
        "inlineMath" => latex(),
        "blockMath" => {
            lines.push(latex());
            String::new()
        }
        kind => {
            let inner: String = node["content"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|child| collect_lines(child, lines))
                .collect();
            if matches!(
                kind,
                "paragraph" | "heading" | "codeBlock" | "detailsSummary"
            ) {
                lines.push(inner);
            }
            String::new()
        }
    }
}

#[cfg(test)]
mod tests;
