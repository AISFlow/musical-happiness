//! The items a mend is written as, and the writing of them into the document.

use fvoci_model::BodyError;
use serde_json::Value;
use yrs::block::{
    BLOCK_ITEM_ANY_REF_NUMBER, BLOCK_ITEM_TYPE_REF_NUMBER, HAS_ORIGIN, HAS_PARENT_SUB,
    HAS_RIGHT_ORIGIN,
};
use yrs::branch::Branch;
use yrs::encoding::write::Write as _;
use yrs::types::TYPE_REFS_XML_ELEMENT;
use yrs::updates::decoder::Decode as _;
use yrs::updates::encoder::{Encode as _, Encoder as _, EncoderV1};
use yrs::{
    Any, BranchID, ClientID, Doc, ID, IdSet, Number, Out, Transact as _, Update, Xml as _,
    XmlElementRef,
};

use super::{LeftAnchor, unmendable};

/// A single item to write in the mender's update run.
pub(super) enum MendItem {
    /// An XML element child of `parent` (a row or a new cell).
    Element {
        left: Option<ID>,
        right: Option<ID>,
        parent: ID,
        tag: String,
    },
    /// An integer attribute on `parent` (a cell), replacing `left` if present.
    Attr {
        left: Option<ID>,
        parent: ID,
        key: &'static str,
        value: i64,
    },
}

impl MendItem {
    pub(super) fn encode(&self, encoder: &mut EncoderV1) {
        match self {
            Self::Element {
                left,
                right,
                parent,
                tag,
            } => {
                let info = BLOCK_ITEM_TYPE_REF_NUMBER
                    | if left.is_some() { HAS_ORIGIN } else { 0 }
                    | if right.is_some() { HAS_RIGHT_ORIGIN } else { 0 };
                encoder.write_info(info);
                if let Some(left) = left {
                    encoder.write_left_id(left);
                }
                if let Some(right) = right {
                    encoder.write_right_id(right);
                }
                if left.is_none() && right.is_none() {
                    encoder.write_parent_info(false);
                    encoder.write_left_id(parent);
                }
                encoder.write_type_ref(TYPE_REFS_XML_ELEMENT);
                encoder.write_key(tag);
            }
            Self::Attr {
                left,
                parent,
                key,
                value,
            } => {
                let info = BLOCK_ITEM_ANY_REF_NUMBER
                    | HAS_PARENT_SUB
                    | if left.is_some() { HAS_ORIGIN } else { 0 };
                encoder.write_info(info);
                if let Some(left) = left {
                    encoder.write_left_id(left);
                } else {
                    encoder.write_parent_info(false);
                    encoder.write_left_id(parent);
                    encoder.write_string(key);
                }
                encoder.write_len(1);
                encoder.write_any(&Any::Number(Number::Int(*value)));
            }
        }
    }
}

/// Applies the encoded `writer` run to `doc` and appends `deleted` as the delete set to
/// return the complete version 1 repair update.
pub(super) fn apply_encoded_mends(
    doc: &Doc,
    mut blocks: Vec<u8>,
    deleted: &mut IdSet,
) -> Result<Vec<u8>, BodyError> {
    // Empty delete set: deletions from `cuts` and `remove_attr` are already in `doc`.
    blocks.push(0);
    let update = Update::decode_v1(&blocks).map_err(|_| unmendable())?;
    blocks.pop();
    {
        let mut txn = doc.transact_mut();
        txn.apply_update(update).map_err(|_| unmendable())?;
        if !txn.delete_set().is_empty() {
            deleted.merge_with(txn.delete_set().clone());
        }
    }
    let mut ds_encoder = EncoderV1::new();
    deleted.encode(&mut ds_encoder);
    blocks.extend_from_slice(&ds_encoder.to_vec());
    Ok(blocks)
}

/// Pushes the items of an empty cell (`tableCell` or `tableHeader`, its child
/// `paragraph`, and its `colspan`/`rowspan` attributes) and returns the cell's ID.
pub(super) fn push_cell(
    items: &mut Vec<MendItem>,
    writer: ClientID,
    clock: &mut u32,
    row_id: ID,
    left: Option<ID>,
    right: Option<ID>,
    cell: &Value,
) -> ID {
    let kind = cell
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("tableCell")
        .to_owned();
    let cell_id = ID::new(writer, *clock);
    items.push(MendItem::Element {
        left,
        right,
        parent: row_id,
        tag: kind,
    });
    *clock += 1;
    items.push(MendItem::Element {
        left: None,
        right: None,
        parent: cell_id,
        tag: "paragraph".to_owned(),
    });
    *clock += 1;
    let given = cell.get("attrs");
    for name in ["colspan", "rowspan"] {
        let value = given
            .and_then(|attrs| attrs.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        items.push(MendItem::Attr {
            left: None,
            parent: cell_id,
            key: name,
            value,
        });
        *clock += 1;
    }
    cell_id
}

/// Returns the exact nested item ID of `cell`'s attribute `name` if it holds a nested
/// shared type (`Branch`), or `Ok(None)` if absent or not a nested shared type.
pub(super) fn nested_attr_id<T: yrs::ReadTxn>(
    txn: &T,
    cell: &XmlElementRef,
    name: &str,
) -> Result<Option<ID>, BodyError> {
    match cell.get_attribute(txn, name) {
        Some(Out::YText(value)) => branch_id(value.as_ref()).map(Some),
        Some(Out::YArray(value)) => branch_id(value.as_ref()).map(Some),
        Some(Out::YMap(value)) => branch_id(value.as_ref()).map(Some),
        Some(Out::YXmlElement(value)) => branch_id(value.as_ref()).map(Some),
        Some(Out::YXmlFragment(value)) => branch_id(value.as_ref()).map(Some),
        Some(Out::YXmlText(value)) => branch_id(value.as_ref()).map(Some),
        _ => Ok(None),
    }
}

/// Removes attribute `name` from `cell`, merges the resulting deletion into `deleted`,
/// and returns the last ID of the removed attribute item (if any) to use as the
/// replacement's left origin.
///
/// For nested shared-type attributes (`ItemContent::Type`), reads the attribute's own
/// `BranchID::Nested` ID before removing it so recursively deleted descendants in
/// `txn.delete_set()` are never mistaken for the attribute item's ID.
pub(super) fn remove_attr(
    doc: &Doc,
    cell: &XmlElementRef,
    name: &str,
    deleted: &mut IdSet,
) -> Result<Option<ID>, BodyError> {
    let mut txn = doc.transact_mut();
    let nested = nested_attr_id(&txn, cell, name)?;
    cell.remove_attribute(&mut txn, &name);
    let ds = txn.delete_set();
    let prev = nested.or_else(|| {
        ds.iter().next().and_then(|(client, ranges)| {
            ranges
                .iter()
                .next_back()
                .and_then(|range| range.end.checked_sub(1))
                .map(|last| ID::new(*client, last))
        })
    });
    if !ds.is_empty() {
        deleted.merge_with(ds.clone());
    }
    Ok(prev)
}

pub(super) fn resolve_anchor(
    anchor: &LeftAnchor,
    last_put: Option<ID>,
) -> Result<Option<ID>, BodyError> {
    match anchor {
        LeftAnchor::Start => Ok(None),
        LeftAnchor::Kept(element) => Ok(Some(nested_id(element)?)),
        LeftAnchor::PreviousPut => Ok(last_put),
    }
}

pub(super) fn nested_id(element: &XmlElementRef) -> Result<ID, BodyError> {
    branch_id(element.as_ref())
}

fn branch_id(branch: &Branch) -> Result<ID, BodyError> {
    match branch.id() {
        BranchID::Nested(id) => Ok(id),
        BranchID::Root(_) => Err(unmendable()),
    }
}
