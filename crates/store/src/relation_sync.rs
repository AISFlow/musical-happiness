//! Two-way board relation pairing and deadlock-free reciprocal card synchronization.
//!
//! Every write that spans two paired boards acquires `LockRank::Container` on all
//! involved boards in strictly ascending identifier order before reading or mutating
//! any row, preventing deadlocks under concurrent bidirectional edits.

mod cards;

use cards::backfill_pairing;
pub(crate) use cards::{
    lock_board_with_paired, lock_with_paired_boards, read_paired_boards, settle_and_sync,
    sync_cards_after_write,
};

/// How often a write that spans paired boards tries to hold them all: each try that
/// finds a board paired while it waited tries again with that board's lock too.
pub(crate) const MAX_LOCK_ATTEMPTS: usize = 3;

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::{
    Block, CardPropertyDefinition, Container, ContainerKind, ContainerPatch, PropertyType,
    RefusalReason, Refusals, is_id,
};

use crate::Store;
use crate::containers;
use crate::db::Scope;
use crate::error::StoreError;

/// Internal outcome of a lock-ordered transaction attempt.
pub(crate) enum SyncAttempt<T> {
    /// Transaction completed with `T`.
    Done(T),
    /// A concurrent pairing introduced additional board IDs that must be locked in order.
    /// An attempt answers this before it writes anything, so that what its transaction
    /// commits is nothing.
    RetryWith(BTreeSet<String>),
}

impl Store {
    /// Applies `patch` to `container_id` and atomically creates, updates, or disconnects
    /// reciprocal two-way relation properties on linked boards inside one transaction.
    ///
    /// A pair made anew is two-way for the links its halves held before as well: they
    /// are mirrored on the other half in the same transaction. Given the board as
    /// `checked` (the server read it to ask for the boards the patch writes), the patch
    /// is applied only while the board's pairings are those of `checked`.
    ///
    /// Returns `(updated_board, reciprocally_updated_boards, cards_whose_links_were_mirrored)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board does not exist,
    /// [`StoreError::Refused`] if a pairing target is missing, invalid or already paired
    /// elsewhere, [`StoreError::InvalidContainer`] if container validation fails, or
    /// [`StoreError::PairingsChanged`] if boards were paired with it while it waited for
    /// them on every attempt, or its pairings are not those of `checked`.
    pub async fn patch_container_syncing_relations(
        &self,
        container_id: &str,
        patch: &ContainerPatch,
        user_id: &str,
        checked: Option<&Container>,
    ) -> Result<(Container, Vec<Container>, Vec<Block>), StoreError> {
        patch.validate()?;
        let mut extra_boards: BTreeSet<String> = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    let board = (container_id, checked);
                    patch_container_attempt(scope, board, patch, user_id, &extra).await
                })
                .await?;
            match attempt {
                SyncAttempt::Done(result) => return Ok(result),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(StoreError::PairingsChanged)
    }
}

async fn patch_container_attempt(
    scope: &mut Scope<'_>,
    (container_id, checked): (&str, Option<&Container>),
    patch: &ContainerPatch,
    user_id: &str,
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<(Container, Vec<Container>, Vec<Block>)>, StoreError> {
    let mut boards_to_lock = read_paired_boards(scope, &[container_id]).await?;
    boards_to_lock.insert(container_id.to_owned());
    boards_to_lock.extend(extra_boards.iter().cloned());
    for prop in &patch.updated_card_properties {
        if let Some(target) = &prop.paired_board_id
            && is_id(target)
        {
            boards_to_lock.insert(target.clone());
        }
    }
    containers::lock_containers(scope, boards_to_lock.iter().map(String::as_str)).await?;

    let before = containers::get_container(scope, container_id).await?;
    let mut missing = BTreeSet::new();
    for prop in &before.card_properties {
        if let Some(target) = &prop.paired_board_id
            && is_id(target)
            && !boards_to_lock.contains(target)
        {
            missing.insert(target.clone());
        }
    }
    if !missing.is_empty() {
        return Ok(SyncAttempt::RetryWith(missing));
    }
    // Paired or unpaired since the server read it: what the patch writes of other boards
    // was not asked of them.
    if checked.is_some_and(|checked| pairings(checked) != pairings(&before)) {
        return Err(StoreError::PairingsChanged);
    }

    let mut after = before.clone();
    patch.apply(&mut after);
    after.check_storable()?;

    let (reciprocals, cards) = reconcile_relation_pairings(
        scope,
        &before,
        &mut after,
        &patch.paired_property_names,
        user_id,
    )
    .await?;
    after.check_storable()?;
    containers::insert_container(scope, &mut after, user_id).await?;
    Ok(SyncAttempt::Done((after, reciprocals, cards)))
}

/// Writes the halves of the pairings `after` disconnects, pairs or names anew on the
/// boards they are on, and mirrors the links of each pair made anew both ways. Returns
/// the boards and the cards it wrote.
async fn reconcile_relation_pairings(
    scope: &mut Scope<'_>,
    before: &Container,
    after: &mut Container,
    paired_names: &BTreeMap<String, String>,
    user_id: &str,
) -> Result<(Vec<Container>, Vec<Block>), StoreError> {
    let mut touched_boards: BTreeMap<String, Container> = BTreeMap::new();
    disconnect_removed_pairings(scope, before, after, &mut touched_boards).await?;
    let made =
        sync_active_pairings(scope, before, after, paired_names, &mut touched_boards).await?;

    let mut saved = Vec::with_capacity(touched_boards.len());
    for (_, mut board) in touched_boards {
        board.check_storable()?;
        containers::insert_container(scope, &mut board, user_id).await?;
        saved.push(board);
    }
    let mut cards: BTreeMap<String, Block> = BTreeMap::new();
    for ((board, prop), (target_board, target_prop)) in &made {
        let halves = [(board, prop), (target_board, target_prop)];
        for [(from_board, from_prop), (to_board, to_prop)] in [halves, [halves[1], halves[0]]] {
            let source = (from_board.as_str(), from_prop.as_str());
            let target = (to_board.as_str(), to_prop.as_str());
            for card in backfill_pairing(scope, source, target, user_id).await? {
                cards.insert(card.id.clone(), card);
            }
        }
    }
    Ok((saved, cards.into_values().collect()))
}

/// The pairings of a board's relations, `(property, board, its property)`: what tells the
/// boards a patch of it writes.
fn pairings(board: &Container) -> BTreeSet<(&str, &str, Option<&str>)> {
    board
        .card_properties
        .iter()
        .filter(|prop| prop.property_type == PropertyType::Relation)
        .filter_map(|prop| {
            let paired = prop.paired_board_id.as_deref()?;
            Some((prop.id.as_str(), paired, prop.paired_property_id.as_deref()))
        })
        .collect()
}

async fn disconnect_removed_pairings(
    scope: &mut Scope<'_>,
    before: &Container,
    after: &mut Container,
    touched_boards: &mut BTreeMap<String, Container>,
) -> Result<(), StoreError> {
    for old_prop in &before.card_properties {
        let (Some(old_board_id), Some(old_paired_prop_id)) = (
            old_prop.paired_board_id.as_deref(),
            old_prop.paired_property_id.as_deref(),
        ) else {
            continue;
        };
        let kept_same = after.card_properties.iter().any(|new_prop| {
            new_prop.id == old_prop.id
                && new_prop.property_type == PropertyType::Relation
                && new_prop.paired_board_id.as_deref() == Some(old_board_id)
                && new_prop.paired_property_id.as_deref() == Some(old_paired_prop_id)
        });
        if kept_same {
            continue;
        }
        if old_board_id == after.id {
            clear_reciprocal_link(
                &mut after.card_properties,
                old_paired_prop_id,
                &after.id,
                &old_prop.id,
            );
            continue;
        }
        if let Some(target_board) = load_mutable_board(scope, touched_boards, old_board_id).await?
            && target_board.workspace_id == after.workspace_id
        {
            clear_reciprocal_link(
                &mut target_board.card_properties,
                old_paired_prop_id,
                &after.id,
                &old_prop.id,
            );
        }
    }
    Ok(())
}

fn clear_reciprocal_link(
    props: &mut [CardPropertyDefinition],
    target_prop_id: &str,
    source_board_id: &str,
    source_prop_id: &str,
) {
    if let Some(other) = props.iter_mut().find(|p| p.id == target_prop_id)
        && other.paired_board_id.as_deref() == Some(source_board_id)
        && other.paired_property_id.as_deref() == Some(source_prop_id)
    {
        other.paired_property_id = None;
    }
}

/// A pair a patch made anew, as `(board, property)` of each half: the links its halves
/// held before are mirrored on the other ([`backfill_pairing`]).
type NewPair = ((String, String), (String, String));

/// Writes the reciprocal half of each pairing of `after` that the patch pairs anew, or
/// whose reciprocal property it names. A pairing that stays as it was is left as it is:
/// its other half is not made again where it is gone (its board in the trash, or its
/// property deleted), and the board it names is not asked for. Returns the pairs made
/// anew.
async fn sync_active_pairings(
    scope: &mut Scope<'_>,
    before: &Container,
    after: &mut Container,
    paired_names: &BTreeMap<String, String>,
    touched_boards: &mut BTreeMap<String, Container>,
) -> Result<Vec<NewPair>, StoreError> {
    let mut made = Vec::new();
    let props_snapshot = after.card_properties.clone();
    for prop in &props_snapshot {
        if prop.property_type != PropertyType::Relation {
            continue;
        }
        let Some(target_board_id) = prop.paired_board_id.as_deref() else {
            continue;
        };
        let custom_name = custom_reciprocal_name(prop, paired_names);
        let kept = before.card_properties.iter().any(|old| {
            old.id == prop.id
                && old.property_type == PropertyType::Relation
                && old.paired_board_id == prop.paired_board_id
                && old.paired_property_id == prop.paired_property_id
        });
        if kept && custom_name.is_none() {
            continue;
        }
        if after.kind != ContainerKind::Board || after.is_template {
            return Err(refusal(
                "updatedCardProperties",
                "two-way or cross-board relations require a non-template board",
            ));
        }
        let name = custom_name.map_or_else(
            || ReciprocalName::Default(default_reciprocal_name(after, prop)),
            |name| ReciprocalName::Asked(name.to_owned()),
        );
        let Some(target_prop_id) = prop.paired_property_id.as_deref() else {
            if target_board_id != after.id {
                check_target_board(scope, touched_boards, after, target_board_id).await?;
            }
            continue;
        };
        let paired = if target_board_id == after.id {
            if target_prop_id == prop.id {
                return Err(refusal(
                    "updatedCardProperties",
                    "a relation property cannot be paired with itself",
                ));
            }
            let source = (after.id.as_str(), prop.id.as_str());
            ensure_reciprocal_property(&mut after.card_properties, target_prop_id, &name, source)?;
            target_prop_id.to_owned()
        } else {
            let target = check_target_board(scope, touched_boards, after, target_board_id).await?;
            pair_with_board(target, after, prop, target_prop_id, (&name, kept))?
        };
        if !kept {
            made.push((
                (after.id.clone(), prop.id.clone()),
                (target_board_id.to_owned(), paired),
            ));
        }
    }
    Ok(made)
}

/// The board `target_board_id` names, read into `touched_boards`, if it may be paired
/// with `source`: a non-template board of its workspace.
async fn check_target_board<'t>(
    scope: &mut Scope<'_>,
    touched_boards: &'t mut BTreeMap<String, Container>,
    source: &Container,
    target_board_id: &str,
) -> Result<&'t mut Container, StoreError> {
    let Some(target_board) = load_mutable_board(scope, touched_boards, target_board_id).await?
    else {
        return Err(refusal(
            "updatedCardProperties",
            "paired target board was not found",
        ));
    };
    if target_board.kind != ContainerKind::Board
        || target_board.is_template
        || target_board.workspace_id != source.workspace_id
    {
        return Err(refusal(
            "updatedCardProperties",
            "paired target must be a non-template board in the same workspace",
        ));
    }
    Ok(target_board)
}

/// Writes the half of `prop` (a property of `after`) on `target`, the property
/// `target_prop_id` names, and returns the identifier of that half. A pair made anew
/// whose half is not there takes, rather than a second property, the half a pairing
/// undone before left on `target` (a relation back to `after`, paired with nothing,
/// named as this half would be), and `prop` is paired with it.
fn pair_with_board(
    target: &mut Container,
    after: &mut Container,
    prop: &CardPropertyDefinition,
    target_prop_id: &str,
    (name, kept): (&ReciprocalName, bool),
) -> Result<String, StoreError> {
    let mut paired = target_prop_id.to_owned();
    if !kept
        && !target.card_properties.iter().any(|p| p.id == paired)
        && let Some(left) = target.card_properties.iter().find(|p| {
            p.property_type == PropertyType::Relation
                && p.paired_board_id.as_deref() == Some(after.id.as_str())
                && p.paired_property_id.is_none()
                && p.name == name.as_str()
        })
    {
        left.id.clone_into(&mut paired);
        if let Some(own) = after.card_properties.iter_mut().find(|p| p.id == prop.id) {
            own.paired_property_id = Some(paired.clone());
        }
    }
    let source = (after.id.as_str(), prop.id.as_str());
    ensure_reciprocal_property(&mut target.card_properties, &paired, name, source)?;
    Ok(paired)
}

/// The name a reciprocal property is given: one asked for by name renames the property
/// where it is there already, and the default only names a new one.
enum ReciprocalName {
    /// Named in `pairedPropertyNames`.
    Asked(String),
    /// The source board's title, else the source property's name.
    Default(String),
}

impl ReciprocalName {
    fn as_str(&self) -> &str {
        match self {
            Self::Asked(name) | Self::Default(name) => name,
        }
    }
}

/// The name `paired_names` gives the reciprocal property of `source_prop`, if it gives one.
fn custom_reciprocal_name<'a>(
    source_prop: &CardPropertyDefinition,
    paired_names: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    paired_names
        .get(&source_prop.id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains('\0'))
}

/// The name of a new reciprocal property that `pairedPropertyNames` does not name: the
/// source board's title, else the source property's name, clamped to
/// [`fvoci_model::PROPERTY_NAME_MAX_CHARS`].
fn default_reciprocal_name(
    source_board: &Container,
    source_prop: &CardPropertyDefinition,
) -> String {
    let title = source_board.title.trim();
    if !title.is_empty() {
        return title
            .chars()
            .take(fvoci_model::PROPERTY_NAME_MAX_CHARS)
            .collect();
    }
    let name = source_prop.name.trim();
    if !name.is_empty() {
        return name
            .chars()
            .take(fvoci_model::PROPERTY_NAME_MAX_CHARS)
            .collect();
    }
    "Related".to_owned()
}

fn ensure_reciprocal_property(
    target_props: &mut Vec<CardPropertyDefinition>,
    target_prop_id: &str,
    name: &ReciprocalName,
    (source_board_id, source_prop_id): (&str, &str),
) -> Result<(), StoreError> {
    if let Some(existing) = target_props.iter_mut().find(|p| p.id == target_prop_id) {
        if existing.property_type != PropertyType::Relation {
            return Err(refusal(
                "updatedCardProperties",
                "pairedPropertyId targets a non-relation property on the paired board",
            ));
        }
        let paired_elsewhere = existing
            .paired_board_id
            .as_deref()
            .is_some_and(|b| b != source_board_id)
            || existing
                .paired_property_id
                .as_deref()
                .is_some_and(|p| p != source_prop_id);
        if paired_elsewhere {
            return Err(refusal(
                "updatedCardProperties",
                "pairedPropertyId is already paired with another property",
            ));
        }
        existing.paired_board_id = Some(source_board_id.to_owned());
        existing.paired_property_id = Some(source_prop_id.to_owned());
        if let ReciprocalName::Asked(asked) = name {
            existing.name.clone_from(asked);
        }
    } else {
        target_props.push(CardPropertyDefinition {
            paired_board_id: Some(source_board_id.to_owned()),
            paired_property_id: Some(source_prop_id.to_owned()),
            ..CardPropertyDefinition::new(target_prop_id, name.as_str(), PropertyType::Relation)
        });
    }
    Ok(())
}

async fn load_mutable_board<'m>(
    scope: &mut Scope<'_>,
    cache: &'m mut BTreeMap<String, Container>,
    board_id: &str,
) -> Result<Option<&'m mut Container>, StoreError> {
    if !cache.contains_key(board_id) {
        let Some(board) = containers::find_container(scope, board_id).await? else {
            return Ok(None);
        };
        cache.insert(board_id.to_owned(), board);
    }
    Ok(cache.get_mut(board_id))
}

fn refusal(field: &str, detail: &str) -> StoreError {
    let mut refused = Refusals::new();
    refused.refuse(field, RefusalReason::Invalid, detail);
    refused.into()
}
