//! The kinds of node and of mark on the list: the attributes of each, and what a node holds.

use super::rules::{Attribute, Rule, optional, required};
use super::{
    BLOCKS, CALLOUT_TONES, COLUMN_BLOCKS, COLUMN_PARTS, DETAILS_PARTS, DOCUMENT_BLOCKS, INLINE,
    LATEX_MAX_CHARS, TRANSCLUSION_HEADING_MAX,
};
use crate::action_button::{ACTION_BUTTON_ICONS, ACTION_BUTTON_LABEL_MAX};
use crate::table_grid::{TABLE_MAX_COLUMNS, TABLE_MAX_ROWS};

/// A kind of node.
#[derive(Debug, Clone, Copy)]
pub(super) struct NodeSpec {
    pub(super) attrs: &'static [Attribute],
    /// The kinds of node allowed directly inside; empty for a leaf.
    pub(super) children: &'static [&'static str],
    /// The fewest children the node has.
    pub(super) min_children: usize,
    /// The most children the node has, if it has a most (a toggle's two parts).
    pub(super) max_children: Option<usize>,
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
const MATH: &[Attribute] = &[required("latex", Rule::NonEmptyText(LATEX_MAX_CHARS))];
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
/// A bi-directional synced block references a `synced_blocks` row by ID.
const SYNCED_BLOCK: &[Attribute] = &[required("id", Rule::Id)];
/// An inline 1-click `/button` block holding a label, optional icon, and 1..=5 actions.
const ACTION_BUTTON: &[Attribute] = &[
    required("label", Rule::NonEmptyText(ACTION_BUTTON_LABEL_MAX)),
    optional("icon", Rule::OneOf(ACTION_BUTTON_ICONS)),
    required("actionsJson", Rule::ActionButtonActions),
];

/// The kind of node of this name, if it is on the list.
pub(super) fn node_spec(name: &str) -> Option<NodeSpec> {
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
        "syncedBlock" => node(SYNCED_BLOCK, LEAF, 0),
        "actionButton" => node(ACTION_BUTTON, LEAF, 0),
        _ => return None,
    })
}

/// The attributes of the mark of this name, if it is on the list.
pub(super) fn mark_spec(name: &str) -> Option<&'static [Attribute]> {
    match name {
        "bold" | "italic" | "strike" | "code" => Some(&[]),
        "link" => Some(LINK),
        "inlineComment" => Some(INLINE_COMMENT),
        "suggestionInsert" | "suggestionDelete" => Some(SUGGESTION),
        _ => None,
    }
}
