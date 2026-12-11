//! Reciprocal card-link synchronization under ordered `LockRank::Container` locks.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fvoci_model::{
    Block, BlockError, BlockType, CARD_VALUES_FIELD, Container, ContainerKind, JsonMap,
    PropertyType, RECURRED_TO_FIELD, RELATION_LIMIT, RelationError, RelationLink, RelationProblem,
    is_id, relation_link_card,
};
use serde_json::Value;

use super::SyncAttempt;
use crate::block_derived::{self, Before};
use crate::blocks;
use crate::board_automations::settle_written;
use crate::containers;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;

/// Reads all paired target board IDs referenced by `board_ids` without acquiring locks,
/// so callers can lock `{board_ids} ∪ paired_boards` in ascending `LockRank::Container` order.
pub(crate) async fn read_paired_boards(
    scope: &mut Scope<'_>,
    board_ids: &[&str],
) -> Result<BTreeSet<String>, StoreError> {
    let mut result = BTreeSet::new();
    if board_ids.is_empty() {
        return Ok(result);
    }
    let mut sql = scope.sql("SELECT card_properties FROM containers WHERE org_id = ");
    sql.bind(scope.org()?)
        .push(" AND id IN (")
        .bind_list(board_ids.iter().map(|id| Id(id)))
        .push(")");
    for row in scope.fetch_all(sql).await? {
        let defs = containers::card_properties_from_row(&row, 0)?;
        for def in defs {
            if def.property_type == PropertyType::Relation
                && let Some(target) = def.paired_board_id
                && is_id(&target)
            {
                result.insert(target);
            }
        }
    }
    Ok(result)
}

/// Locks `initial_boards`, `extra_boards`, and every board paired with `initial_boards`
/// in strictly ascending identifier order, returning the complete locked board set.
///
/// The pairings are read before the locks are taken, so once they are held they are
/// read again: a pairing written while this waited for a board (which a pairing writes
/// under that board's lock) names a board that is not held, and that board is answered
/// ([`SyncAttempt::RetryWith`]) for an attempt that holds it too, before the caller has
/// written anything that a commit of the attempt would keep.
pub(crate) async fn lock_with_paired_boards(
    scope: &mut Scope<'_>,
    initial_boards: &[&str],
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<BTreeSet<String>>, StoreError> {
    let mut all = read_paired_boards(scope, initial_boards).await?;
    for id in initial_boards {
        if is_id(id) {
            all.insert((*id).to_owned());
        }
    }
    all.extend(extra_boards.iter().cloned());
    containers::lock_containers(scope, all.iter().map(String::as_str)).await?;
    let missing: BTreeSet<String> = read_paired_boards(scope, initial_boards)
        .await?
        .into_iter()
        .filter(|board| !all.contains(board))
        .collect();
    if missing.is_empty() {
        Ok(SyncAttempt::Done(all))
    } else {
        Ok(SyncAttempt::RetryWith(missing))
    }
}

/// Locks `board_id` and every board paired with it, as [`lock_with_paired_boards`] does,
/// for a write that does not try again: one that finds a board paired while it waited
/// fails before it writes anything.
///
/// # Errors
///
/// Returns [`StoreError::PairingsChanged`] if the board was paired with another while
/// this waited for it, and what taking the locks returns.
pub(crate) async fn lock_board_with_paired(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<BTreeSet<String>, StoreError> {
    match lock_with_paired_boards(scope, &[board_id], &BTreeSet::new()).await? {
        SyncAttempt::Done(locked) => Ok(locked),
        SyncAttempt::RetryWith(_) => Err(StoreError::PairingsChanged),
    }
}

/// Settles what a write left the rules of its boards ([`settle_written`], which reads
/// `written` again in place), then mirrors the two-way links of the cards of `written`,
/// from what `before` holds of them to what the write and the rules left, with the next
/// cards their completions made. A rule sets no relation, but one that completes a card
/// that repeats makes its next card with the card's links: a card the rules changed
/// outside `written` (one commented on) is mirrored as new, which leaves a link mirrored
/// before as it is. Returns what the rules changed or made outside `written`, then the
/// cards the links wrote.
///
/// # Errors
///
/// As [`settle_written`] and [`sync_cards_after_write`].
pub(crate) async fn settle_and_sync(
    scope: &mut Scope<'_>,
    written: &mut [Block],
    before: impl IntoIterator<Item = Block>,
    locked: &BTreeSet<String>,
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let mut changed = settle_written(scope, written).await?;
    let mut before: HashMap<String, Block> = before
        .into_iter()
        .map(|card| (card.id.clone(), card))
        .collect();
    let pairs = written
        .iter()
        .chain(&changed)
        .filter(|block| block.block_type == BlockType::Card)
        .map(|after| (before.remove(&after.id), after.clone()))
        .collect();
    let pairs = with_next_cards(scope, pairs).await?;
    changed.extend(sync_cards_after_write(scope, &pairs, locked, user_id).await?);
    Ok(changed)
}

/// `written` with the next card each written card made as it was completed (one that
/// names another next card, `recurredTo`, than it did before), as a card that is new: a
/// next card is made with the completed card's values, whose two-way links it then has
/// as well.
///
/// # Errors
///
/// Returns the store's error if a next card cannot be read.
async fn with_next_cards(
    scope: &mut Scope<'_>,
    mut written: Vec<(Option<Block>, Block)>,
) -> Result<Vec<(Option<Block>, Block)>, StoreError> {
    let next_of = |block: &Block| {
        block
            .fields
            .get(RECURRED_TO_FIELD)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let made: Vec<String> = written
        .iter()
        .filter_map(|(before, after)| {
            let next = next_of(after)?;
            (before.as_ref().and_then(next_of).as_deref() != Some(next.as_str())).then_some(next)
        })
        .collect();
    for next in made {
        if let Some(card) = blocks::find_block(scope, &next).await? {
            written.push((None, card));
        }
    }
    Ok(written)
}

/// Mirrors the links that the cards of `source_board` hold in `source_prop` onto the
/// cards of `target_board` they name, in `target_prop`: a pairing made anew is two-way
/// for the links that were there before it as well. Each card of `target_board` is
/// written once, with every link it gets, so the pairing writes at most as many cards
/// as a board holds. A card the links would take past [`RELATION_LIMIT`] refuses the
/// pairing. Returns the cards written.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] with [`RelationProblem::TooMany`] for a card of
/// `target_board` that would be linked from more cards than a value holds, and the
/// store's error.
pub(crate) async fn backfill_pairing(
    scope: &mut Scope<'_>,
    (source_board, source_prop): (&str, &str),
    (target_board, target_prop): (&str, &str),
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let mut sql = blocks::select_blocks(scope);
    sql.push_bind(" WHERE container_id = ", Id(source_board))
        // `properties` is CARD_VALUES_FIELD: a card that holds the property at all.
        .push(" AND type = 'card' AND jsonb_typeof(fields -> 'properties' -> ")
        .bind(source_prop)
        .push(") = 'array'");
    let sources = blocks::fetch_blocks(scope, sql).await?;
    let mut linking: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for source in sources.iter().filter(|card| !card.is_template()) {
        for target_card in relation_card_ids(Some(source), source_prop) {
            linking.entry(target_card).or_default().push(&source.id);
        }
    }
    let mut updated = Vec::with_capacity(linking.len());
    for (target_card, from) in &linking {
        let target = (target_board, target_card.as_str(), target_prop);
        if let Some(written) =
            apply_reciprocal_link(scope, target, from, LinkMutation::Add, user_id).await?
        {
            updated.push(written);
        }
    }
    Ok(updated)
}

/// Synchronizes reciprocal two-way relation links for every card in `written` (`(before, after)`).
///
/// # Errors
///
/// Returns [`StoreError::PairingsChanged`] if a card's board is paired with a board
/// outside `locked_boards` (which [`lock_with_paired_boards`] answers before any write
/// for the boards it was given), so that the caller's transaction keeps nothing of the
/// write; and what a reciprocal write refuses.
pub(crate) async fn sync_cards_after_write(
    scope: &mut Scope<'_>,
    written: &[(Option<Block>, Block)],
    locked_boards: &BTreeSet<String>,
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let mut board_cache: HashMap<String, Container> = HashMap::new();
    let mut updated_targets: BTreeMap<String, Block> = BTreeMap::new();

    for (before, after) in written {
        if after.block_type != BlockType::Card || after.is_template() {
            continue;
        }
        let Some(source_board) = cached_board(scope, &mut board_cache, &after.container_id).await?
        else {
            continue;
        };
        let paired_props = paired_relation_specs(source_board);
        if paired_props.is_empty() {
            continue;
        }
        let source_workspace = source_board.workspace_id.clone();

        for (prop_id, target_board_id, target_prop_id) in paired_props {
            let old_ids = relation_card_ids(before.as_ref(), &prop_id);
            let new_ids = relation_card_ids(Some(after), &prop_id);
            if old_ids == new_ids {
                continue;
            }
            if !locked_boards.contains(&target_board_id) {
                return Err(StoreError::PairingsChanged);
            }
            if !reciprocal_pair_is_valid(
                scope,
                &mut board_cache,
                &source_workspace,
                &after.container_id,
                &prop_id,
                &target_board_id,
                &target_prop_id,
            )
            .await?
            {
                continue;
            }
            let target = (target_board_id.as_str(), target_prop_id.as_str());
            let diff = (&old_ids, &new_ids);
            sync_link_diff(
                scope,
                target,
                &after.id,
                diff,
                user_id,
                &mut updated_targets,
            )
            .await?;
        }
    }

    Ok(updated_targets.into_values().collect())
}

fn paired_relation_specs(board: &Container) -> Vec<(String, String, String)> {
    board
        .card_properties
        .iter()
        .filter_map(|p| {
            if p.property_type == PropertyType::Relation {
                Some((
                    p.id.clone(),
                    p.paired_board_id.clone()?,
                    p.paired_property_id.clone()?,
                ))
            } else {
                None
            }
        })
        .collect()
}

async fn reciprocal_pair_is_valid(
    scope: &mut Scope<'_>,
    board_cache: &mut HashMap<String, Container>,
    source_workspace: &str,
    source_board_id: &str,
    source_prop_id: &str,
    target_board_id: &str,
    target_prop_id: &str,
) -> Result<bool, StoreError> {
    let Some(target_board) = cached_board(scope, board_cache, target_board_id).await? else {
        return Ok(false);
    };
    Ok(target_board.kind == ContainerKind::Board
        && !target_board.is_template
        && target_board.workspace_id == source_workspace
        && target_board.card_properties.iter().any(|p| {
            p.id == target_prop_id
                && p.property_type == PropertyType::Relation
                && p.paired_board_id.as_deref() == Some(source_board_id)
                && p.paired_property_id.as_deref() == Some(source_prop_id)
        }))
}

/// Adds `source_card_id` to the cards of `target_board_id` that `old_ids` does not name and
/// `new_ids` does, in `target_prop_id`, and takes it from those it names no more.
async fn sync_link_diff(
    scope: &mut Scope<'_>,
    (target_board_id, target_prop_id): (&str, &str),
    source_card_id: &str,
    (old_ids, new_ids): (&BTreeSet<String>, &BTreeSet<String>),
    user_id: &str,
    updated_targets: &mut BTreeMap<String, Block>,
) -> Result<(), StoreError> {
    let changes = [
        (new_ids.difference(old_ids), LinkMutation::Add),
        (old_ids.difference(new_ids), LinkMutation::Remove),
    ];
    for (target_cards, mutation) in changes {
        for target_card_id in target_cards {
            let target = (target_board_id, target_card_id.as_str(), target_prop_id);
            if let Some(updated) =
                apply_reciprocal_link(scope, target, &[source_card_id], mutation, user_id).await?
            {
                updated_targets.insert(updated.id.clone(), updated);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkMutation {
    Add,
    Remove,
}

/// Adds the cards of `sources` to, or takes them from, the links the card
/// `(board, card, property)` of `target` holds in that property, in one write of the
/// card; `None` where the card is none of the board's, or the links stay as they were.
async fn apply_reciprocal_link(
    scope: &mut Scope<'_>,
    (target_board_id, target_card_id, target_prop_id): (&str, &str, &str),
    sources: &[&str],
    mutation: LinkMutation,
    user_id: &str,
) -> Result<Option<Block>, StoreError> {
    let Some(existing) = blocks::find_block(scope, target_card_id).await? else {
        return Ok(None);
    };
    if existing.container_id != target_board_id
        || existing.block_type != BlockType::Card
        || existing.is_template()
    {
        return Ok(None);
    }
    let mut updated = existing.clone();
    let props_obj = updated
        .fields
        .entry(CARD_VALUES_FIELD.to_owned())
        .or_insert_with(|| Value::Object(JsonMap::new()));
    let Some(props) = props_obj.as_object_mut() else {
        return Ok(None);
    };
    let mut links: Vec<Value> = props
        .get(target_prop_id)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let changed = mutate_link_list(
        &mut links,
        target_card_id,
        target_prop_id,
        sources,
        mutation,
    )?;
    if !changed {
        return Ok(None);
    }
    props.insert(target_prop_id.to_owned(), Value::Array(links));
    updated
        .validate()
        .map_err(|source| StoreError::InvalidBlock {
            id: updated.id.clone(),
            source,
        })?;
    let now = scope.now_millis();
    updated.updated_at = now.max(existing.updated_at.saturating_add(1));
    user_id.clone_into(&mut updated.modified_by);

    let mut sql = scope.sql("UPDATE blocks SET fields = ");
    sql.bind(Param::jsonb(&updated.fields)?)
        .push_bind(", modified_by = ", OptId(&updated.modified_by))
        .push_bind(", updated_at = ", Time(updated.updated_at))
        .push_bind(" WHERE id = ", Id(&updated.id))
        .push_bind(" AND container_id = ", Id(&updated.container_id));
    scope.execute(sql).await?;

    block_derived::refresh(
        scope,
        &updated,
        Before::Stored(&existing),
        NewBodyFiles::Unchecked,
    )
    .await?;
    crate::card_events::note_changes(scope, &existing, &updated, user_id, Telling::Nobody).await?;
    crate::webhook_outbox::note_changed(scope, &existing, &updated, user_id).await?;
    Ok(Some(updated))
}

fn mutate_link_list(
    links: &mut Vec<Value>,
    target_card_id: &str,
    target_prop_id: &str,
    sources: &[&str],
    mutation: LinkMutation,
) -> Result<bool, StoreError> {
    let before_len = links.len();
    match mutation {
        LinkMutation::Add => {
            for source in sources {
                if links
                    .iter()
                    .any(|item| relation_link_card(item) == Some(source))
                {
                    continue;
                }
                if links.len() >= RELATION_LIMIT {
                    return Err(StoreError::InvalidBlock {
                        id: target_card_id.to_owned(),
                        source: BlockError::from(RelationError::new(
                            target_prop_id,
                            RelationProblem::TooMany,
                        )),
                    });
                }
                links.push(RelationLink::new(*source).to_value());
            }
        }
        LinkMutation::Remove => links
            .retain(|item| relation_link_card(item).is_none_or(|card| !sources.contains(&card))),
    }
    Ok(links.len() != before_len)
}

async fn cached_board<'c>(
    scope: &mut Scope<'_>,
    cache: &'c mut HashMap<String, Container>,
    board_id: &str,
) -> Result<Option<&'c Container>, StoreError> {
    if !cache.contains_key(board_id) {
        let Some(board) = containers::find_container(scope, board_id).await? else {
            return Ok(None);
        };
        cache.insert(board_id.to_owned(), board);
    }
    Ok(cache.get(board_id))
}

fn relation_card_ids(block: Option<&Block>, prop_id: &str) -> BTreeSet<String> {
    let Some(block) = block else {
        return BTreeSet::new();
    };
    block
        .card_values()
        .and_then(|values| values.get(prop_id))
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(relation_link_card)
                .map(str::to_owned)
                .collect()
        })
}
