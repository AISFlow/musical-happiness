//! Two-way board relation pairing and deadlock-free reciprocal card synchronization.
//!
//! Every write that spans two paired boards acquires `LockRank::Container` on all
//! involved boards in strictly ascending identifier order before reading or mutating
//! any row, preventing deadlocks under concurrent bidirectional edits.

mod cards;

pub(crate) use cards::{lock_with_paired_boards, read_paired_boards, sync_cards_after_write};

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::{
    CardPropertyDefinition, Container, ContainerError, ContainerKind, ContainerPatch, PropertyType,
    RefusalReason, Refusals, is_id,
};

use crate::Store;
use crate::containers;
use crate::db::Scope;
use crate::error::StoreError;

/// Maximum retries if a concurrent pairing adds a board below our highest held lock.
const MAX_LOCK_RETRIES: usize = 3;

/// Internal outcome of a lock-ordered transaction attempt.
pub(crate) enum SyncAttempt<T> {
    /// Transaction completed with `T`.
    Done(T),
    /// A concurrent pairing introduced additional board IDs that must be locked in order.
    RetryWith(BTreeSet<String>),
}

impl Store {
    /// Applies `patch` to `container_id` and atomically creates, updates, or disconnects
    /// reciprocal two-way relation properties on linked boards inside one transaction.
    ///
    /// Returns `(updated_board, reciprocally_updated_boards)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board or a paired target board does not exist,
    /// [`StoreError::Refused`] if a pairing target is invalid or already paired elsewhere,
    /// or [`StoreError::InvalidContainer`] if container validation fails.
    pub async fn patch_container_syncing_relations(
        &self,
        container_id: &str,
        patch: &ContainerPatch,
        user_id: &str,
    ) -> Result<(Container, Vec<Container>), StoreError> {
        patch.validate().map_err(ContainerError::from)?;
        let mut extra_boards: BTreeSet<String> = BTreeSet::new();
        for _ in 0..MAX_LOCK_RETRIES {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    patch_container_attempt(scope, container_id, patch, user_id, &extra).await
                })
                .await?;
            match attempt {
                SyncAttempt::Done(result) => return Ok(result),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(StoreError::Database(sqlx::Error::Protocol(
            "relation pairing lock set changed concurrently; please retry".to_owned(),
        )))
    }
}

async fn patch_container_attempt(
    scope: &mut Scope<'_>,
    container_id: &str,
    patch: &ContainerPatch,
    user_id: &str,
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<(Container, Vec<Container>)>, StoreError> {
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

    let mut after = before.clone();
    patch.apply(&mut after);
    after.check_storable()?;

    let reciprocals = reconcile_relation_pairings(
        scope,
        &before,
        &mut after,
        &patch.paired_property_names,
        user_id,
    )
    .await?;
    after.check_storable()?;
    containers::insert_container(scope, &mut after, user_id).await?;
    Ok(SyncAttempt::Done((after, reciprocals)))
}

async fn reconcile_relation_pairings(
    scope: &mut Scope<'_>,
    before: &Container,
    after: &mut Container,
    paired_names: &BTreeMap<String, String>,
    user_id: &str,
) -> Result<Vec<Container>, StoreError> {
    let mut touched_boards: BTreeMap<String, Container> = BTreeMap::new();
    disconnect_removed_pairings(scope, before, after, &mut touched_boards).await?;
    sync_active_pairings(scope, after, paired_names, &mut touched_boards).await?;

    let mut saved = Vec::with_capacity(touched_boards.len());
    for (_, mut board) in touched_boards {
        board.check_storable()?;
        containers::insert_container(scope, &mut board, user_id).await?;
        saved.push(board);
    }
    Ok(saved)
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

async fn sync_active_pairings(
    scope: &mut Scope<'_>,
    after: &mut Container,
    paired_names: &BTreeMap<String, String>,
    touched_boards: &mut BTreeMap<String, Container>,
) -> Result<(), StoreError> {
    let props_snapshot = after.card_properties.clone();
    for prop in &props_snapshot {
        if prop.property_type != PropertyType::Relation {
            continue;
        }
        let Some(target_board_id) = prop.paired_board_id.as_deref() else {
            continue;
        };
        if after.kind != ContainerKind::Board || after.is_template {
            return Err(refusal(
                "updatedCardProperties",
                "two-way or cross-board relations require a non-template board",
            ));
        }
        let desired_name = reciprocal_property_name(after, prop, paired_names);
        if target_board_id == after.id {
            if let Some(target_prop_id) = prop.paired_property_id.as_deref() {
                if target_prop_id == prop.id {
                    return Err(refusal(
                        "updatedCardProperties",
                        "a relation property cannot be paired with itself",
                    ));
                }
                ensure_reciprocal_property(
                    &mut after.card_properties,
                    target_prop_id,
                    &desired_name,
                    &after.id,
                    &prop.id,
                )?;
            }
            continue;
        }

        let Some(target_board) = load_mutable_board(scope, touched_boards, target_board_id).await?
        else {
            return Err(refusal(
                "updatedCardProperties",
                "paired target board was not found",
            ));
        };
        if target_board.kind != ContainerKind::Board
            || target_board.is_template
            || target_board.workspace_id != after.workspace_id
        {
            return Err(refusal(
                "updatedCardProperties",
                "paired target must be a non-template board in the same workspace",
            ));
        }
        if let Some(target_prop_id) = prop.paired_property_id.as_deref() {
            ensure_reciprocal_property(
                &mut target_board.card_properties,
                target_prop_id,
                &desired_name,
                &after.id,
                &prop.id,
            )?;
        }
    }
    Ok(())
}

fn reciprocal_property_name(
    source_board: &Container,
    source_prop: &CardPropertyDefinition,
    paired_names: &BTreeMap<String, String>,
) -> String {
    if let Some(custom) = paired_names
        .get(&source_prop.id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains('\0'))
    {
        return custom.to_owned();
    }
    let title = source_board.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    let name = source_prop.name.trim();
    if !name.is_empty() {
        return name.to_owned();
    }
    "Related".to_owned()
}

fn ensure_reciprocal_property(
    target_props: &mut Vec<CardPropertyDefinition>,
    target_prop_id: &str,
    desired_name: &str,
    source_board_id: &str,
    source_prop_id: &str,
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
    } else {
        target_props.push(CardPropertyDefinition {
            id: target_prop_id.to_owned(),
            name: desired_name.to_owned(),
            property_type: PropertyType::Relation,
            options: Vec::new(),
            paired_board_id: Some(source_board_id.to_owned()),
            paired_property_id: Some(source_prop_id.to_owned()),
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
