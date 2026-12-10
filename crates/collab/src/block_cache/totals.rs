//! Whole-document aggregate counts and limits enforced by [`super::BlockCache`] and
//! [`crate::repair`].

use fvoci_model::{
    BODY_MAX_ACTION_BUTTONS, BODY_MAX_BOARD_VIEWS, BODY_MAX_BYTES, BODY_MAX_NODES,
    BODY_MAX_SYNCED_BLOCKS, BODY_MAX_TRANSCLUSIONS, Body, BodyError,
};

/// Compact JSON byte length of `{"content":[],"type":"doc"}` around a document's blocks.
pub(super) const DOC_WRAPPER_BYTES: usize = r#"{"content":[],"type":"doc"}"#.len();

/// Compact JSON byte length of a single empty paragraph `{"type":"paragraph"}`.
pub(super) const EMPTY_PARAGRAPH_BYTES: usize = r#"{"type":"paragraph"}"#.len();

/// Per-block counts of wide document embeds capped across a whole body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EmbedCounts {
    pub(crate) board_views: u32,
    pub(crate) transclusions: u32,
    pub(crate) synced_blocks: u32,
    pub(crate) action_buttons: u32,
}

impl EmbedCounts {
    pub(crate) fn from_body(body: &Body) -> Self {
        Self {
            board_views: u32::try_from(body.board_view_count()).unwrap_or(u32::MAX),
            transclusions: u32::try_from(body.transclusion_count()).unwrap_or(u32::MAX),
            synced_blocks: u32::try_from(body.synced_block_count()).unwrap_or(u32::MAX),
            action_buttons: u32::try_from(body.action_button_count()).unwrap_or(u32::MAX),
        }
    }

    pub(crate) fn bump_kind(&mut self, kind: &str) {
        match kind {
            "boardView" => self.board_views = self.board_views.saturating_add(1),
            "transclusion" => self.transclusions = self.transclusions.saturating_add(1),
            "syncedBlock" => self.synced_blocks = self.synced_blocks.saturating_add(1),
            "actionButton" => self.action_buttons = self.action_buttons.saturating_add(1),
            _ => {}
        }
    }

    pub(crate) fn add_assign(&mut self, other: Self) {
        self.board_views = self.board_views.saturating_add(other.board_views);
        self.transclusions = self.transclusions.saturating_add(other.transclusions);
        self.synced_blocks = self.synced_blocks.saturating_add(other.synced_blocks);
        self.action_buttons = self.action_buttons.saturating_add(other.action_buttons);
    }
}

/// Whole-document running sums of wide document embeds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EmbedTotals {
    pub(crate) board_views: u64,
    pub(crate) transclusions: u64,
    pub(crate) synced_blocks: u64,
    pub(crate) action_buttons: u64,
}

impl EmbedTotals {
    pub(crate) fn add(&mut self, counts: EmbedCounts) {
        self.board_views = self
            .board_views
            .saturating_add(u64::from(counts.board_views));
        self.transclusions = self
            .transclusions
            .saturating_add(u64::from(counts.transclusions));
        self.synced_blocks = self
            .synced_blocks
            .saturating_add(u64::from(counts.synced_blocks));
        self.action_buttons = self
            .action_buttons
            .saturating_add(u64::from(counts.action_buttons));
    }

    pub(crate) fn sub(&mut self, counts: EmbedCounts) {
        self.board_views = self
            .board_views
            .saturating_sub(u64::from(counts.board_views));
        self.transclusions = self
            .transclusions
            .saturating_sub(u64::from(counts.transclusions));
        self.synced_blocks = self
            .synced_blocks
            .saturating_sub(u64::from(counts.synced_blocks));
        self.action_buttons = self
            .action_buttons
            .saturating_sub(u64::from(counts.action_buttons));
    }

    fn check(self) -> Result<(), BodyError> {
        if self.board_views > u64::try_from(BODY_MAX_BOARD_VIEWS).unwrap_or(u64::MAX) {
            return Err(BodyError::TooManyBoardViews);
        }
        if self.transclusions > u64::try_from(BODY_MAX_TRANSCLUSIONS).unwrap_or(u64::MAX) {
            return Err(BodyError::TooManyTransclusions);
        }
        if self.synced_blocks > u64::try_from(BODY_MAX_SYNCED_BLOCKS).unwrap_or(u64::MAX) {
            return Err(BodyError::TooManySyncedBlocks);
        }
        if self.action_buttons > u64::try_from(BODY_MAX_ACTION_BUTTONS).unwrap_or(u64::MAX) {
            return Err(BodyError::TooManyActionButtons);
        }
        Ok(())
    }
}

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
    /// Wide embed counts in this block or inside a toggle it holds.
    pub(crate) embeds: EmbedCounts,
}

/// Running sums across all cached top-level blocks.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RunningTotals {
    pub(super) nodes: u64,
    pub(super) embeds: EmbedTotals,
    pub(super) json_bytes: u64,
}

impl RunningTotals {
    pub(super) fn add(&mut self, summary: BlockSummary) {
        self.nodes = self.nodes.saturating_add(u64::from(summary.nodes));
        self.embeds.add(summary.embeds);
        self.json_bytes = self
            .json_bytes
            .saturating_add(u64::from(summary.json_bytes));
    }

    pub(super) fn sub(&mut self, summary: BlockSummary) {
        self.nodes = self.nodes.saturating_sub(u64::from(summary.nodes));
        self.embeds.sub(summary.embeds);
        self.json_bytes = self
            .json_bytes
            .saturating_sub(u64::from(summary.json_bytes));
    }

    pub(super) const fn workspace_embeds(&self) -> u64 {
        self.embeds
            .board_views
            .saturating_add(self.embeds.synced_blocks)
            .saturating_add(self.embeds.action_buttons)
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

/// Whole-document aggregate counts checked against node, embed, and byte limits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DocTotals {
    pub(crate) blocks: usize,
    pub(crate) nodes: u64,
    pub(crate) embeds: EmbedTotals,
    pub(crate) json_bytes: u64,
    pub(crate) is_empty_doc: bool,
}

/// Enforces whole-document node, embed, and byte limits in the exact order of
/// [`fvoci_model::Body::parse`].
pub(crate) fn check_totals(totals: DocTotals) -> Result<(), BodyError> {
    if totals.blocks == 0 {
        return Ok(());
    }
    let max_nodes = u64::try_from(BODY_MAX_NODES).unwrap_or(u64::MAX);
    if 1_u64.saturating_add(totals.nodes) > max_nodes {
        return Err(BodyError::TooManyNodes);
    }
    totals.embeds.check()?;
    if totals.is_empty_doc {
        return Ok(());
    }
    let max_bytes = u64::try_from(BODY_MAX_BYTES).unwrap_or(u64::MAX);
    if document_json_bytes(totals.json_bytes, totals.blocks) > max_bytes {
        return Err(BodyError::TooLarge);
    }
    Ok(())
}
