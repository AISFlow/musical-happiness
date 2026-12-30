//! One top-level element of the body: its projection and validation, whether it is in the
//! root's list, and its ID.

use std::collections::HashSet;

use fvoci_model::{Body, BodyError};
use serde_json::json;
use yrs::branch::Branch;
use yrs::{BranchID, ID, ReadTxn, Xml as _, XmlElementRef, XmlFragmentRef, XmlOut};

use super::totals::{DOC_WRAPPER_BYTES, EMPTY_PARAGRAPH_BYTES};
use super::{BlockCache, BlockEntry, BlockSummary, EmbedCounts};
use crate::project::{json_size_of, project_element};

/// Projects and validates a single top-level `XmlElement` at depth 2 using
/// [`fvoci_model::Body::parse`], returning its compact summary and file IDs while
/// immediately dropping the temporary JSON tree.
pub(crate) fn project_and_validate_block<T: ReadTxn>(
    txn: &T,
    element: &XmlElementRef,
) -> Result<BlockEntry, BodyError> {
    let (value, nodes, has_empty_row_text) = project_element(txn, element)?;
    let wrapped = json!({"type": "doc", "content": [value]});
    let parsed = Body::parse(wrapped)?;
    match parsed {
        None => Ok(BlockEntry {
            summary: BlockSummary {
                nodes: 1,
                json_bytes: u32::try_from(EMPTY_PARAGRAPH_BYTES).unwrap_or(u32::MAX),
                is_empty_paragraph: true,
                has_empty_row_text,
                embeds: EmbedCounts::default(),
            },
            file_ids: Box::new([]),
        }),
        Some(body) => {
            let block_bytes = json_size_of(&body.document().0).saturating_sub(DOC_WRAPPER_BYTES);
            let file_ids: Box<[String]> = body.file_ids().into_iter().map(str::to_owned).collect();
            Ok(BlockEntry {
                summary: BlockSummary {
                    nodes: u32::try_from(nodes).unwrap_or(u32::MAX),
                    json_bytes: u32::try_from(block_bytes).unwrap_or(u32::MAX),
                    is_empty_paragraph: false,
                    has_empty_row_text,
                    embeds: EmbedCounts::from_body(&body),
                },
                file_ids,
            })
        }
    }
}

/// Memoized classifier verifying that newly inserted `XmlElement`s belong to `root`'s
/// sequence list (`parent_sub` is `None`) rather than a map entry (`parent_sub` is
/// `Some(_)`), visiting each root-list item at most once across `apply_delta`.
///
/// In `yrs 0.28`, `Xml::parent()` returns `Some(XmlOut::Fragment(root))` for map entries
/// attached to `root` as well as list children, whereas each `Branch` links sequence
/// items (`parent_sub == None`) into `branch.start` and map entries into disjoint chains
/// in `branch.map`. Walking `Siblings::next_back` until hitting either an already-cached
/// (or already-confirmed) root-list element or the list's leftmost `XmlOut` and matching
/// that head against `root.first_child()` distinguishes `branch.start` from every map
/// chain (including multi-client concurrent map chains on the same key).
#[derive(Default)]
pub(super) struct RootListCheck {
    in_list: HashSet<ID>,
    not_in_list: HashSet<ID>,
}

impl RootListCheck {
    pub(super) fn is_direct_list_child<T: ReadTxn>(
        &mut self,
        txn: &T,
        cache: &BlockCache,
        root: &XmlFragmentRef,
        first_child_id: Option<&BranchID>,
        id: ID,
        element: &XmlElementRef,
    ) -> bool {
        if !matches!(element.parent(), Some(XmlOut::Fragment(parent)) if parent == *root) {
            return false;
        }
        if cache.contains(&id) || self.in_list.contains(&id) {
            return true;
        }
        if self.not_in_list.contains(&id) {
            return false;
        }
        let mut visited = vec![id];
        let mut leftmost = BranchID::Nested(id);
        let mut siblings = element.siblings(txn);
        while let Some(prev) = siblings.next_back() {
            let prev_branch_id = prev.id();
            if let BranchID::Nested(prev_id) = &prev_branch_id {
                if matches!(prev, XmlOut::Element(_))
                    && (cache.contains(prev_id) || self.in_list.contains(prev_id))
                {
                    self.in_list.extend(visited);
                    return true;
                }
                if self.not_in_list.contains(prev_id) {
                    self.not_in_list.extend(visited);
                    return false;
                }
                if matches!(prev, XmlOut::Element(_)) {
                    visited.push(*prev_id);
                }
            }
            leftmost = prev_branch_id;
        }
        if first_child_id == Some(&leftmost) {
            self.in_list.extend(visited);
            true
        } else {
            self.not_in_list.extend(visited);
            false
        }
    }
}

/// Returns the immutable nested [`ID`] of an XML element, or `None` for a root branch.
#[must_use]
pub(crate) fn element_id(element: &XmlElementRef) -> Option<ID> {
    let branch: &Branch = element.as_ref();
    match branch.id() {
        BranchID::Nested(id) => Some(id),
        BranchID::Root(_) => None,
    }
}
