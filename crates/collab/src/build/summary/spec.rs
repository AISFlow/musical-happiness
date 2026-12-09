//! The allowlist of a body as the prefill checks it: which node stands where, with which
//! attributes, as [`fvoci_model::Body::parse`] has them.

use fvoci_model::action_button::{ACTION_BUTTON_ICONS, ACTION_BUTTON_LABEL_MAX};
use fvoci_model::{TABLE_MAX_COLUMNS, TABLE_MAX_ROWS};

use super::LATEX_MAX;

pub(super) const BLOCKS: &[&str] = &[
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
pub(super) const DOCUMENT_BLOCKS: &[&str] = &[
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
    "table",
    "details",
    "callout",
    "boardView",
    "transclusion",
    "columnList",
    "syncedBlock",
    "actionButton",
];
pub(super) const COLUMN_BLOCKS: &[&str] = &[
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
    "callout",
    "boardView",
];
/// The parts of a toggle, in the order it holds them.
pub(super) const DETAILS_PARTS: &[&str] = &["detailsSummary", "detailsContent"];
pub(super) const INLINE: &[&str] = &["text", "hardBreak", "mention", "reference", "inlineMath"];
pub(super) const LEAF: &[&str] = &[];

#[derive(Clone, Copy)]
pub(super) enum AttrRule {
    Text(usize),
    NonEmptyText(usize),
    Integer(i32, i32),
    Boolean,
    Language,
    Id,
    WebUrl,
    OneOf(&'static [&'static str]),
    ActionButtonActions,
}

#[derive(Clone, Copy)]
pub(super) struct AttrSpec {
    pub(super) name: &'static str,
    pub(super) rule: AttrRule,
    pub(super) required: bool,
}

const fn req(name: &'static str, rule: AttrRule) -> AttrSpec {
    AttrSpec {
        name,
        rule,
        required: true,
    }
}

const fn opt(name: &'static str, rule: AttrRule) -> AttrSpec {
    AttrSpec {
        name,
        rule,
        required: false,
    }
}

const HEADING_ATTRS: &[AttrSpec] = &[req("level", AttrRule::Integer(1, 3))];
const ORDERED_LIST_ATTRS: &[AttrSpec] = &[opt("start", AttrRule::Integer(0, 1_000_000_000))];
const TASK_ITEM_ATTRS: &[AttrSpec] = &[req("checked", AttrRule::Boolean)];
const CODE_BLOCK_ATTRS: &[AttrSpec] = &[opt("language", AttrRule::Language)];
const IMAGE_ATTRS: &[AttrSpec] = &[
    req("fileId", AttrRule::NonEmptyText(100)),
    opt("alt", AttrRule::Text(1000)),
];
const FILE_ATTRS: &[AttrSpec] = &[req("fileId", AttrRule::NonEmptyText(100))];
const CELL_ATTRS: &[AttrSpec] = &[
    opt("colspan", AttrRule::Integer(1, 20)),
    opt("rowspan", AttrRule::Integer(1, 200)),
];
const _: () = assert!(
    TABLE_MAX_COLUMNS == 20 && TABLE_MAX_ROWS == 200,
    "cell span rules must match fvoci_model table limits"
);
const MENTION_ATTRS: &[AttrSpec] = &[req("userId", AttrRule::Id)];
const REFERENCE_ATTRS: &[AttrSpec] = &[req("id", AttrRule::Id)];
const BOARD_VIEW_ATTRS: &[AttrSpec] = &[req("viewId", AttrRule::Id)];
const TRANSCLUSION_ATTRS: &[AttrSpec] = &[
    req("id", AttrRule::Id),
    opt("heading", AttrRule::NonEmptyText(300)),
];
const BOOKMARK_CARD_ATTRS: &[AttrSpec] = &[
    req("url", AttrRule::WebUrl),
    req("domain", AttrRule::NonEmptyText(253)),
    req("title", AttrRule::NonEmptyText(240)),
    opt("description", AttrRule::Text(400)),
    opt("siteName", AttrRule::Text(120)),
];
const SYNCED_BLOCK_ATTRS: &[AttrSpec] = &[req("id", AttrRule::Id)];
const ACTION_BUTTON_ATTRS: &[AttrSpec] = &[
    req("label", AttrRule::NonEmptyText(ACTION_BUTTON_LABEL_MAX)),
    opt("icon", AttrRule::OneOf(ACTION_BUTTON_ICONS)),
    req("actionsJson", AttrRule::ActionButtonActions),
];
const MATH_ATTRS: &[AttrSpec] = &[req("latex", AttrRule::NonEmptyText(LATEX_MAX))];
const CALLOUT_ATTRS: &[AttrSpec] = &[req(
    "tone",
    AttrRule::OneOf(&["info", "tip", "warn", "danger"]),
)];

#[derive(Clone, Copy)]
pub(super) struct NodeSpec {
    pub(super) attrs: &'static [AttrSpec],
    pub(super) children: &'static [&'static str],
    pub(super) min_children: usize,
    pub(super) max_children: Option<usize>,
}

const fn node_spec_def(
    attrs: &'static [AttrSpec],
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

const fn bounded_node_spec_def(
    attrs: &'static [AttrSpec],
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

pub(super) fn node_spec(kind: &str) -> Option<NodeSpec> {
    Some(match kind {
        "paragraph" | "detailsSummary" => node_spec_def(&[], INLINE, 0),
        "heading" => node_spec_def(HEADING_ATTRS, INLINE, 0),
        "bulletList" => node_spec_def(&[], &["listItem"], 1),
        "orderedList" => node_spec_def(ORDERED_LIST_ATTRS, &["listItem"], 1),
        "listItem" | "blockquote" => node_spec_def(&[], BLOCKS, 1),
        "table" => node_spec_def(&[], &["tableRow"], 1),
        "tableRow" => node_spec_def(&[], &["tableHeader", "tableCell"], 0),
        "tableHeader" | "tableCell" => node_spec_def(CELL_ATTRS, BLOCKS, 1),
        "taskList" => node_spec_def(&[], &["taskItem"], 1),
        "taskItem" => node_spec_def(TASK_ITEM_ATTRS, BLOCKS, 1),
        "codeBlock" => node_spec_def(CODE_BLOCK_ATTRS, &["text"], 0),
        "horizontalRule" | "hardBreak" => node_spec_def(&[], LEAF, 0),
        "image" => node_spec_def(IMAGE_ATTRS, LEAF, 0),
        "file" => node_spec_def(FILE_ATTRS, LEAF, 0),
        "mention" => node_spec_def(MENTION_ATTRS, LEAF, 0),
        "reference" => node_spec_def(REFERENCE_ATTRS, LEAF, 0),
        "inlineMath" | "blockMath" => node_spec_def(MATH_ATTRS, LEAF, 0),
        "details" => {
            bounded_node_spec_def(&[], DETAILS_PARTS, DETAILS_PARTS.len(), DETAILS_PARTS.len())
        }
        "detailsContent" => node_spec_def(&[], DOCUMENT_BLOCKS, 1),
        // As many columns as the model's allowlist takes: one at least, for a row that two
        // who each took a column off leave with one, and no most.
        "columnList" => node_spec_def(&[], &["columnItem"], 1),
        "columnItem" => node_spec_def(&[], COLUMN_BLOCKS, 1),
        "callout" => node_spec_def(CALLOUT_ATTRS, BLOCKS, 1),
        "boardView" => node_spec_def(BOARD_VIEW_ATTRS, LEAF, 0),
        "transclusion" => node_spec_def(TRANSCLUSION_ATTRS, LEAF, 0),
        "bookmarkCard" => node_spec_def(BOOKMARK_CARD_ATTRS, LEAF, 0),
        "syncedBlock" => node_spec_def(SYNCED_BLOCK_ATTRS, LEAF, 0),
        "actionButton" => node_spec_def(ACTION_BUTTON_ATTRS, LEAF, 0),
        _ => return None,
    })
}
