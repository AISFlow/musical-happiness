//! Whole-document aggregate counts and limits enforced by [`super::BlockCache`] and
//! [`crate::repair`].

use fvoci_model::{
    BODY_MAX_BOARD_VIEWS, BODY_MAX_BYTES, BODY_MAX_NODES, BODY_MAX_TRANSCLUSIONS, BodyError,
};

/// Compact JSON byte length of `{"content":[],"type":"doc"}` around a document's blocks.
pub(super) const DOC_WRAPPER_BYTES: usize = r#"{"content":[],"type":"doc"}"#.len();

/// Compact JSON byte length of a single empty paragraph `{"type":"paragraph"}`.
pub(super) const EMPTY_PARAGRAPH_BYTES: usize = r#"{"type":"paragraph"}"#.len();

/// Compact validated summary of one live top-level block under [`crate::FIELD`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockSummary {
    /// Total JSON nodes in this block (the block itself plus all descendants).
    pub(crate) nodes: u32,
    /// Exact compact JSON byte length of this block as serialized by `serde_json`.
    pub(crate) json_bytes: u32,
    /// Whether this block is an empty paragraph (`{"type":"paragraph"}`).
    pub(crate) is_empty_paragraph: bool,
    /// Whether any `tableRow` inside this block contains an empty `XmlText` child,
    /// which `repair::Survey::row` deletes during a repair even though `project` skips it.
    pub(crate) has_empty_row_text: bool,
    /// The board views in this block: the block itself, or those of what a toggle hides.
    pub(crate) board_views: u32,
    /// The transclusions in this block: the block itself, or those of what a toggle hides.
    pub(crate) transclusions: u32,
}

/// Running sums across all cached top-level blocks.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RunningTotals {
    pub(super) nodes: u64,
    pub(super) board_views: u64,
    pub(super) transclusions: u64,
    pub(super) json_bytes: u64,
}

impl RunningTotals {
    pub(super) fn add(&mut self, summary: BlockSummary) {
        self.nodes = self.nodes.saturating_add(u64::from(summary.nodes));
        self.board_views = self
            .board_views
            .saturating_add(u64::from(summary.board_views));
        self.transclusions = self
            .transclusions
            .saturating_add(u64::from(summary.transclusions));
        self.json_bytes = self
            .json_bytes
            .saturating_add(u64::from(summary.json_bytes));
    }

    pub(super) fn sub(&mut self, summary: BlockSummary) {
        self.nodes = self.nodes.saturating_sub(u64::from(summary.nodes));
        self.board_views = self
            .board_views
            .saturating_sub(u64::from(summary.board_views));
        self.transclusions = self
            .transclusions
            .saturating_sub(u64::from(summary.transclusions));
        self.json_bytes = self
            .json_bytes
            .saturating_sub(u64::from(summary.json_bytes));
    }
}

/// Exact compact JSON byte length of `{"content":[...],"type":"doc"}` for `block_count`
/// non-empty blocks whose individual compact JSON lengths sum to `sum_block_bytes`.
#[must_use]
pub(super) fn document_json_bytes(sum_block_bytes: u64, block_count: usize) -> u64 {
    let wrapper = u64::try_from(DOC_WRAPPER_BYTES).unwrap_or(u64::MAX);
    let commas = u64::try_from(block_count.saturating_sub(1)).unwrap_or(u64::MAX);
    wrapper
        .saturating_add(sum_block_bytes)
        .saturating_add(commas)
}

/// Whole-document aggregate counts checked against `BODY_MAX_NODES`,
/// `BODY_MAX_BOARD_VIEWS`, `BODY_MAX_TRANSCLUSIONS` and `BODY_MAX_BYTES`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DocTotals {
    pub(crate) blocks: usize,
    pub(crate) nodes: u64,
    pub(crate) board_views: u64,
    pub(crate) transclusions: u64,
    pub(crate) json_bytes: u64,
    pub(crate) is_empty_doc: bool,
}

/// Enforces `BODY_MAX_NODES`, `BODY_MAX_BOARD_VIEWS`, `BODY_MAX_TRANSCLUSIONS` and
/// `BODY_MAX_BYTES` in the exact order of [`fvoci_model::Body::parse`].
pub(crate) fn check_totals(totals: DocTotals) -> Result<(), BodyError> {
    if totals.blocks == 0 {
        return Ok(());
    }
    let max_nodes = u64::try_from(BODY_MAX_NODES).unwrap_or(u64::MAX);
    if 1_u64.saturating_add(totals.nodes) > max_nodes {
        return Err(BodyError::TooManyNodes);
    }
    if totals.board_views > u64::try_from(BODY_MAX_BOARD_VIEWS).unwrap_or(u64::MAX) {
        return Err(BodyError::TooManyBoardViews);
    }
    if totals.transclusions > u64::try_from(BODY_MAX_TRANSCLUSIONS).unwrap_or(u64::MAX) {
        return Err(BodyError::TooManyTransclusions);
    }
    if totals.is_empty_doc {
        return Ok(());
    }
    let max_bytes = u64::try_from(BODY_MAX_BYTES).unwrap_or(u64::MAX);
    if document_json_bytes(totals.json_bytes, totals.blocks) > max_bytes {
        return Err(BodyError::TooLarge);
    }
    Ok(())
}
