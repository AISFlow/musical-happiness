//! The checks of the card property values and view filter/dependency rules a write gives
//! a block, beyond their shape ([`fvoci_model::Block::validate`]): what fits the kinds
//! of the board's properties, what a card relation names, and
//! whether an active Gantt dependency relation stays acyclic.
//!
//! A relation value names cards of the block's board, in the trash or out of it, or of
//! the board its property is paired with (`pairedBoardId`), whose cards the server let
//! the writer name. Which ones it names is asked once every block of a write is stored,
//! so that two new cards of one write may name each other. A card of any other board is
//! answered as one that is not there at all: who may not see that board learns nothing
//! of it.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockError, BlockFields, BlockType, CardPropertyDefinition, JsonMap, JsonMapMut,
    JsonMapRef, PropertyValue, RelationError, RelationProblem, check_relation_value,
    relation_link_card, relation_links_to_value, relation_property_ids, tidy_copied_relations,
    validate_card_property_kinds, validate_view_filter_values,
};
use serde_json::Value;

use crate::containers;
use crate::db::{Id, Scope, SqlFragment};
use crate::error::StoreError;

/// How many identifiers one query of [`types_on_board`] asks for, twice (live and in the
/// trash): within what PostgreSQL binds in one statement.
const LOOKUP_CHUNK: usize = 500;

/// The cards a relation value of a written block names that it did not name before:
/// those are asked for when the write is stored ([`check_named_cards`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedCards {
    block_id: String,
    /// Board on which the source block lives (used for same-board Gantt cycle checks).
    source_board_id: String,
    /// Board on which the referenced cards must live (`paired_board_id` or `source_board_id`).
    board_id: String,
    property: String,
    ids: Vec<String>,
}

/// Checks the property values or view filter/dependency settings a write changes of a
/// block, against what `existing` (the block as it is stored, if it is) has.
///
/// Returns what the relation values name that they did not name before, to be asked for
/// once the write is stored: an identifier a value had is not asked for again.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] for the first value that is refused.
pub(crate) async fn check_written(
    scope: &mut Scope<'_>,
    block: &mut Block,
    existing: Option<&Block>,
) -> Result<Vec<NamedCards>, StoreError> {
    if block.block_type == BlockType::View {
        check_written_view(scope, block, existing).await?;
    }
    let written = written_values(block, existing);
    if written.is_empty() {
        return Ok(Vec::new());
    }
    let Some(board) = containers::find_container(scope, &block.container_id).await? else {
        return Ok(Vec::new());
    };
    check_kinds(&block.id, &written, &board.card_properties)?;
    if block.block_type != BlockType::Card {
        return Ok(Vec::new());
    }
    let before = existing.and_then(Block::card_values);
    collect_written_relations(block, &written, before, &board.card_properties)
}

/// Checks the values a write of `block` over `existing` changes against
/// `definitions`, the properties of its board, as [`check_written`] checks them, without
/// reading anything: the rules of a board ask it of a card before they write it.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] for a value of a kind its property does not
/// take.
pub(crate) fn check_values(
    block: &Block,
    existing: Option<&Block>,
    definitions: &[CardPropertyDefinition],
) -> Result<(), StoreError> {
    check_kinds(&block.id, &written_values(block, existing), definitions)
}

/// The values of `block` that those of `existing` do not hold as they are.
fn written_values(block: &Block, existing: Option<&Block>) -> JsonMap {
    let before = existing.and_then(Block::card_values);
    block.card_values().map_or_default(|JsonMapRef(values)| {
        values
            .iter()
            .filter(|(id, value)| before.and_then(|before| before.0.get(*id)) != Some(*value))
            .map(|(id, value)| (id.clone(), value.clone()))
            .collect()
    })
}

/// Checks the kinds of `written`, values of the block `block_id`, against `definitions`.
fn check_kinds(
    block_id: &str,
    written: &JsonMap,
    definitions: &[CardPropertyDefinition],
) -> Result<(), StoreError> {
    validate_card_property_kinds(written, definitions).map_err(|error| StoreError::InvalidBlock {
        id: block_id.to_owned(),
        source: BlockError::from(error),
    })
}

/// Checks the property values of `card`, a new card that is no view, against
/// `definitions`, the properties of its board as it is held: as [`check_written`] checks
/// those of a new block, without reading the board again. Returns what its relation
/// values name, to be asked for once the write is stored.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] for the first value that is refused.
pub(crate) fn check_new_card(
    card: &mut Block,
    definitions: &[CardPropertyDefinition],
) -> Result<Vec<NamedCards>, StoreError> {
    let Some(values) = card.card_values() else {
        return Ok(Vec::new());
    };
    validate_card_property_kinds(values, definitions).map_err(|error| {
        StoreError::InvalidBlock {
            id: card.id.clone(),
            source: error.into(),
        }
    })?;
    let relations = relation_property_ids(definitions);
    if card.block_type != BlockType::Card
        || !values.0.keys().any(|id| relations.contains(id.as_str()))
    {
        return Ok(Vec::new());
    }
    let written = JsonMap::from(values);
    collect_written_relations(card, &written, None, definitions)
}

async fn check_written_view(
    scope: &mut Scope<'_>,
    block: &Block,
    existing: Option<&Block>,
) -> Result<(), StoreError> {
    let filter = block.fields.view_filter();
    let filter_changed =
        filter.is_some() && existing.and_then(|e| e.fields.view_filter()) != filter;
    let gantt_dep = gantt_dep_of(&block.fields);
    let prev_gantt_dep = existing.and_then(|e| gantt_dep_of(&e.fields));
    let dep_changed = gantt_dep.is_some() && gantt_dep != prev_gantt_dep;
    if !filter_changed && !dep_changed {
        return Ok(());
    }
    let Some(board) = containers::find_container(scope, &block.container_id).await? else {
        return Ok(());
    };
    if filter_changed {
        validate_view_filter_values(&block.fields, &board.card_properties).map_err(|error| {
            StoreError::InvalidBlock {
                id: block.id.clone(),
                source: error.into(),
            }
        })?;
    }
    if let Some(dep_id) = gantt_dep.filter(|_| dep_changed)
        && relation_property_ids(&board.card_properties).contains(dep_id)
        && board_has_relation_cycle(scope, &board.id, dep_id).await?
    {
        return Err(StoreError::InvalidBlock {
            id: block.id.clone(),
            source: RelationError::new(dep_id, RelationProblem::Cycle).into(),
        });
    }
    Ok(())
}

fn gantt_dep_of(fields: &JsonMap) -> Option<&str> {
    if fields.view_type() != Some("gantt") {
        return None;
    }
    fields
        .get_str("dependencyPropertyId")
        .filter(|id| !id.is_empty())
}

fn collect_written_relations(
    block: &mut Block,
    written: &JsonMap,
    before: Option<JsonMapRef<'_>>,
    definitions: &[CardPropertyDefinition],
) -> Result<Vec<NamedCards>, StoreError> {
    let invalid = |id: &str, source: BlockError| StoreError::InvalidBlock {
        id: id.to_owned(),
        source,
    };
    let relation_targets: HashMap<&str, Option<&str>> = definitions
        .iter()
        .filter(|def| {
            !def.id.is_empty() && def.property_type == fvoci_model::PropertyType::Relation
        })
        .map(|def| (def.id.as_str(), def.paired_board_id.as_deref()))
        .collect();
    let mut named = Vec::new();
    let mut normalized = Vec::new();
    for (property, value) in written {
        let Some(&paired_board) = relation_targets.get(property.as_str()) else {
            continue;
        };
        let had: HashSet<&str> = before
            .and_then(|before| before.0.get(property))
            .and_then(Value::as_array)
            .map_or_default(|items| items.iter().filter_map(relation_link_card).collect());
        let Some(links) =
            check_relation_value(&block.id, property, &PropertyValue(value.clone()), &had)
                .map_err(|error| invalid(&block.id, error.into()))?
        else {
            continue;
        };
        normalized.push((property.clone(), relation_links_to_value(&links)));
        let ids: Vec<String> = links
            .into_iter()
            .filter(|link| !had.contains(link.card.as_str()))
            .map(|link| link.card)
            .collect();
        if !ids.is_empty() {
            named.push(NamedCards {
                block_id: block.id.clone(),
                source_board_id: block.container_id.clone(),
                board_id: paired_board.unwrap_or(&block.container_id).to_owned(),
                property: property.clone(),
                ids,
            });
        }
    }
    if !normalized.is_empty() {
        if let Some(JsonMapMut(values)) = block.card_values_mut() {
            values.extend(normalized.into_iter().map(|(k, v)| (k, v.0)));
        }
        block.validate().map_err(|s| invalid(&block.id, s))?;
    }
    Ok(named)
}

/// Checks that what relation values name are cards of their blocks' boards, in the
/// trash or out of it, and that active Gantt dependency properties remain acyclic.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] with a [`RelationError`] for the first value
/// that names a block of its board that is no card
/// ([`RelationProblem::NotACard`]), a card that is not on its board
/// ([`RelationProblem::CardNotFound`]), or an edge closing a Gantt dependency cycle
/// ([`RelationProblem::Cycle`]).
pub(crate) async fn check_named_cards(
    scope: &mut Scope<'_>,
    named: &[NamedCards],
) -> Result<(), StoreError> {
    if named.is_empty() {
        return Ok(());
    }
    let mut by_board: HashMap<&str, HashSet<&str>> = HashMap::new();
    for value in named {
        by_board
            .entry(&value.board_id)
            .or_default()
            .extend(value.ids.iter().map(String::as_str));
    }
    let mut types: HashMap<&str, HashMap<String, BlockType>> = HashMap::new();
    for (board_id, ids) in by_board {
        let ids: Vec<&str> = ids.into_iter().collect();
        types.insert(board_id, types_on_board(scope, board_id, &ids).await?);
    }
    for value in named {
        let found = types.get(value.board_id.as_str());
        for id in &value.ids {
            let problem = match found.and_then(|found| found.get(id)) {
                Some(BlockType::Card) => continue,
                Some(_) => RelationProblem::NotACard,
                None => RelationProblem::CardNotFound,
            };
            return Err(StoreError::InvalidBlock {
                id: value.block_id.clone(),
                source: RelationError::new(&value.property, problem).into(),
            });
        }
    }
    check_gantt_dependency_cycles(scope, named).await
}

/// The types of the blocks of a board among `ids`, in the trash or out of it.
async fn types_on_board(
    scope: &mut Scope<'_>,
    board_id: &str,
    ids: &[&str],
) -> Result<HashMap<String, BlockType>, StoreError> {
    let mut trashed_type = SqlFragment::of(&["CASE WHEN block_type <> '' THEN block_type ELSE "]);
    trashed_type
        .push_fragment(&scope.json_text("block", "type"))
        .push(" END");
    let mut types = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(LOOKUP_CHUNK) {
        let mut sql = scope.sql("SELECT id, type FROM blocks WHERE container_id = ");
        sql.bind(Id(board_id))
            .push(" AND id IN (")
            .bind_list(chunk.iter().map(|id| Id(id)))
            .push(") UNION ALL SELECT id, ")
            .push(&trashed_type)
            .push(" FROM deleted_blocks WHERE container_id = ")
            .bind(Id(board_id))
            .push(" AND id IN (")
            .bind_list(chunk.iter().map(|id| Id(id)))
            .push(")");
        for row in scope.fetch_all(sql).await? {
            types.insert(
                row.id(0)?,
                crate::blocks::block_type_column(&row, 1, "type")?,
            );
        }
    }
    Ok(types)
}

/// Clears what copied blocks can no longer be stored with: malformed fields
/// ([`Block::drop_malformed_fields`]), the values of cards that no longer fit their
/// board's definitions, as [`fvoci_model::clear_values_of_another_kind`] does, and of
/// relation values what a write would refuse ([`tidy_copied_relations`]).
pub(crate) fn clear_copied_values(blocks: &mut [Block], definitions: &[CardPropertyDefinition]) {
    for block in blocks {
        block.drop_malformed_fields();
        let id = block.id.clone();
        if let Some(JsonMapMut(values)) = block.card_values_mut() {
            fvoci_model::clear_values_of_another_kind(&mut *values, definitions);
            tidy_copied_relations(values, &id, definitions);
        }
    }
}

mod cycles;
mod keep;
pub(crate) use self::cycles::check_restored_dependencies;
use self::cycles::{board_has_relation_cycle, check_gantt_dependency_cycles};
pub(crate) use keep::keep_cards_of_board;
