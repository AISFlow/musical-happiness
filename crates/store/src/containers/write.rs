//! Container creation, patching, property reordering, and per-container row locking.

use std::collections::BTreeSet;

use fvoci_model::{
    Container, ContainerError, ContainerKind, ContainerMember, ContainerPatch, ContainerRole,
};

use super::membership::save_member;
use super::{CONTAINER_COLUMNS, find_container, get_container};
use crate::Store;
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::{block_derived, card_numbers, container_kinds, members};

impl Store {
    /// Inserts `container`, or updates the board that already has its identifier.
    ///
    /// `container` is updated to what was stored: `user_id` as modifier and the current time
    /// as modification time and, for a new board, `user_id` as creator and the current
    /// time as creation time. An update leaves the stored workspace, creator and creation time
    /// alone, and `container` comes back with those.
    ///
    /// A template stored on behalf of no user (the empty `user_id`) is a built-in
    /// template: `is_builtin` is set, whatever `container` says. No other board is
    /// built-in, and an update never changes whether a board is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidContainer`], and nothing written, for a board that may
    /// not be stored ([`Container::check_storable`]) and for one that exists as of another
    /// kind; [`StoreError::Database`] if a statement fails.
    pub async fn insert_container(
        &self,
        container: &mut Container,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| insert_container(scope, container, user_id).await)
            .await
    }

    /// Inserts or updates `container` as [`Store::insert_container`] does and makes its creator
    /// an administrator and editor of it. Returns that membership.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if its creator does not work there, or a database error.
    pub async fn insert_container_with_admin(
        &self,
        container: &mut Container,
        user_id: &str,
    ) -> Result<ContainerMember, StoreError> {
        self.transaction(async |scope| insert_container_with_admin(scope, container, user_id).await)
            .await
    }

    /// Applies `patch` to the board with the given identifier and returns the patched
    /// board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board.
    pub async fn patch_container(
        &self,
        container_id: &str,
        patch: &ContainerPatch,
        user_id: &str,
    ) -> Result<Container, StoreError> {
        self.transaction(async |scope| patch_container(scope, container_id, patch, user_id).await)
            .await
    }

    /// Puts the card properties of a board into the order of their identifiers in
    /// `order`, which names each of them once, and returns the board, marked as modified
    /// by `user_id` now. The board is held from before it is read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board, and
    /// [`StoreError::InvalidContainer`], and nothing written, if `order` does not name each
    /// property once ([`Container::reorder_card_properties`]).
    pub async fn reorder_card_properties(
        &self,
        container_id: &str,
        order: &[String],
        user_id: &str,
    ) -> Result<Container, StoreError> {
        self.transaction(async |scope| {
            hold_container(scope, container_id).await?;
            let mut container = get_container(scope, container_id).await?;
            container.reorder_card_properties(order)?;
            insert_container(scope, &mut container, user_id).await?;
            Ok(container)
        })
        .await
    }
}

pub(crate) async fn insert_container(
    scope: &mut Scope<'_>,
    container: &mut Container,
    user_id: &str,
) -> Result<(), StoreError> {
    // Every way a board is stored comes through here: created, patched, duplicated,
    // imported.
    container.check_storable()?;
    // A board that exists is held while it is read and written.
    lock_container(scope, &container.id).await?;
    let existing = find_container(scope, &container.id).await?;
    // A template stored on behalf of no user is the system's own: a built-in template.
    // Nothing a caller puts into `container` changes that, and it never changes afterwards.
    container.is_builtin = match &existing {
        Some(existing) => existing.is_builtin,
        None => user_id.is_empty() && container.is_template,
    };
    let now = scope.now_millis();
    user_id.clone_into(&mut container.modified_by);
    container.updated_at = now;
    container.deleted_at = None;

    if let Some(existing) = existing {
        // A board is of the kind it was made as: nothing stores it as of another.
        if existing.kind != container.kind {
            return Err(ContainerError::KindChanges {
                stored: existing.kind,
                asked: container.kind,
            }
            .into());
        }
        let derived_changed = container.kind == ContainerKind::Board
            && (existing.card_properties != container.card_properties
                || existing.due_date_property_id != container.due_date_property_id
                || existing.done_when != container.done_when
                || existing.is_template != container.is_template);
        let access_unchanged = existing.visibility == container.visibility
            && existing.minimum_role == container.minimum_role
            && existing.is_template == container.is_template
            && existing.card_properties == container.card_properties;
        // A board stays in its workspace, and who made it and when does not change: `container`
        // comes back with what is stored, whatever the caller put there.
        container.workspace_id = existing.workspace_id;
        container.created_by = existing.created_by;
        container.created_at = existing.created_at;
        let mut sql = scope.sql("UPDATE containers SET ");
        if access_unchanged {
            sql.changing_no_access();
        }
        sql.push_bind("modified_by = ", OptId(&container.modified_by))
            .push_bind(", visibility = ", container.visibility.as_str())
            .push_bind(", minimum_role = ", container.minimum_role.as_str())
            .push_bind(", title = ", &container.title)
            .push_bind(", description = ", &container.description)
            .push_bind(", icon = ", &container.icon)
            .push_bind(", show_description = ", container.show_description)
            .push_bind(", is_template = ", container.is_template)
            .push_bind(", template_version = ", container.template_version)
            .push_bind(", properties = ", Param::jsonb(&container.properties)?)
            .push_bind(
                ", card_properties = ",
                Param::jsonb(&container.card_properties)?,
            )
            .push_bind(
                ", due_date_property_id = ",
                Param::OptText(container.due_date_property_id.clone()),
            )
            .push_bind(
                ", done_when = ",
                Param::opt_jsonb(container.done_when.as_ref())?,
            )
            .push_bind(
                ", card_id_prefix = ",
                Param::OptText(container.card_id_prefix.clone()),
            )
            .push_bind(", updated_at = ", Time(container.updated_at))
            .push_bind(" WHERE id = ", Id(&container.id));
        if scope
            .execute(sql)
            .await
            .map_err(card_numbers::prefix_taken)?
            == 0
        {
            return Err(StoreError::not_found(format_args!(
                "board ID={}",
                container.id
            )));
        }
        if derived_changed {
            block_derived::refresh_board_cards(scope, container).await?;
        }
        Ok(())
    } else {
        user_id.clone_into(&mut container.created_by);
        container.created_at = now;
        insert_container_row(scope, container).await
    }
}

/// Inserts a board row with every column as `container` has it. For a new board, and for
/// one that comes back from the trash. A diary is put down only where one may be
/// ([`crate::diaries::check_place`]).
pub(crate) async fn insert_container_row(
    scope: &mut Scope<'_>,
    container: &Container,
) -> Result<(), StoreError> {
    crate::diaries::check_place(scope, container).await?;
    let mut sql = scope.sql(["INSERT INTO containers (", CONTAINER_COLUMNS, ") VALUES ("]);
    sql.bind(Id(&container.id))
        .push_bind(", ", Id(&container.workspace_id))
        .push_bind(", ", OptId(&container.created_by))
        .push_bind(", ", OptId(&container.modified_by))
        .push_bind(", ", container.visibility.as_str())
        .push_bind(", ", container.minimum_role.as_str())
        .push_bind(", ", &container.title)
        .push_bind(", ", &container.description)
        .push_bind(", ", &container.icon)
        .push_bind(", ", container.show_description)
        .push_bind(", ", container.is_template)
        .push_bind(", ", container.is_builtin)
        .push_bind(", ", container.template_version)
        .push_bind(", ", Param::jsonb(&container.properties)?)
        .push_bind(", ", Param::jsonb(&container.card_properties)?)
        .push_bind(", ", Time(container.created_at))
        .push_bind(", ", Time(container.updated_at))
        .push_bind(", ", container.kind.as_str())
        .push_bind(", ", Param::OptText(container.due_date_property_id.clone()))
        .push_bind(", ", Param::opt_jsonb(container.done_when.as_ref())?)
        .push_bind(", ", Param::OptText(container.card_id_prefix.clone()))
        .push(")");
    scope
        .execute(sql)
        .await
        .map_err(card_numbers::prefix_taken)?;
    Ok(())
}

pub(crate) async fn insert_container_with_admin(
    scope: &mut Scope<'_>,
    container: &mut Container,
    user_id: &str,
) -> Result<ContainerMember, StoreError> {
    insert_container(scope, container, user_id).await?;
    // Its admin is its creator (`user_id`, or the stored one of a board that existed).
    members::hold_creator(scope, &container.workspace_id, &container.created_by).await?;
    let member = ContainerMember::new(&container.id, &container.created_by, ContainerRole::Admin);
    save_member(scope, &member).await?;
    Ok(member)
}

async fn patch_container(
    scope: &mut Scope<'_>,
    container_id: &str,
    patch: &ContainerPatch,
    user_id: &str,
) -> Result<Container, StoreError> {
    // Before the board is looked at: applying the patch would drop a definition without
    // an identifier silently.
    patch.validate()?;
    // Held before the board is read: of two patches at once, the second is applied to
    // what the first left.
    hold_container(scope, container_id).await?;
    let mut container = get_container(scope, container_id).await?;
    patch.apply(&mut container);
    insert_container(scope, &mut container, user_id).await?;
    Ok(container)
}

/// Makes the transaction the only one that changes what is on the board, and who is
/// on it, until it ends; says whether the board exists.
///
/// What a write to a board decides on, it reads first: that a block's parent is there,
/// what is below a block that is deleted, whether there is another administrator. This
/// keeps what was read true until the write that relied on it. Every such write takes
/// the lock before it reads, so they queue up per board and read what the one before
/// them left.
///
/// The board's row is locked, in the mode that leaves alone rows of other
/// tables that are stored for the board at the same time.
pub(crate) async fn lock_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<bool, StoreError> {
    Ok(lock_container_of_kind(scope, container_id).await?.is_some())
}

/// Locks a board as [`lock_container`] does, and says of what kind it is, which stays as
/// it is whatever is written; `None` if there is no such board.
pub(crate) async fn lock_container_of_kind(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Option<ContainerKind>, StoreError> {
    let mut sql = scope.sql("SELECT id, kind FROM containers WHERE id = ");
    sql.bind(Id(container_id));
    scope
        .first_held::<(String, String)>(LockRank::Container, sql, RowLock::NoKeyUpdate)
        .await?
        .map(|(_, kind)| container_kinds::kind_from_text(&kind))
        .transpose()
}

/// Locks a board as [`lock_container`] does; one that is not there is not found.
pub(crate) async fn hold_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<(), StoreError> {
    if lock_container(scope, container_id).await? {
        return Ok(());
    }
    Err(StoreError::not_found(format_args!(
        "board ID={container_id}"
    )))
}

/// Holds a board that is about to be deleted against everything that is stored for it:
/// the lock the deletion of the row takes anyway, taken before the board is read.
///
/// [`lock_container`] leaves alone whoever stores a row that refers to the board (a
/// membership, a file record, a filing). A row stored between the reading of what goes
/// to the trash and the deletion would go with the board and not be in the trash. This
/// lock waits for such rows that are being stored and shuts out later ones, which then
/// find no board.
pub(crate) async fn lock_container_for_deletion(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT id FROM containers WHERE id = ");
    sql.bind(Id(container_id));
    let held: Option<String> = scope
        .first_held(LockRank::Container, sql, RowLock::Update)
        .await?;
    Ok(held.is_some())
}

/// Takes the lock of [`lock_container_for_deletion`] on the boards `container_ids`, in
/// the order of their identifiers, as [`lock_containers`] does. For a write that
/// deletes more than one board, before it holds anything under them: a board's lock
/// made stronger once its blocks are held, or a later board, waits for those who hold
/// it more weakly while they may wait for what this write holds.
pub(crate) async fn lock_containers_for_deletion(
    scope: &mut Scope<'_>,
    container_ids: &BTreeSet<&str>,
) -> Result<(), StoreError> {
    for container_id in container_ids {
        lock_container_for_deletion(scope, container_id).await?;
    }
    Ok(())
}

/// Takes the lock of [`lock_container`] on several boards, in the order of their
/// identifiers whatever order they are given in: two writes that span the same boards
/// then queue up instead of each holding what the other waits for. For a write that
/// touches more than one board, before it touches any.
pub(crate) async fn lock_containers<'a>(
    scope: &mut Scope<'_>,
    container_ids: impl IntoIterator<Item = &'a str>,
) -> Result<(), StoreError> {
    let ordered: BTreeSet<&str> = container_ids.into_iter().collect();
    for container_id in ordered {
        lock_container(scope, container_id).await?;
    }
    Ok(())
}
