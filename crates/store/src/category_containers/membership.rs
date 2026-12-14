//! Membership-guarded sidebar category filing and removal cleanup.

use fvoci_model::{ContainerVisibility, WorkspaceRole, new_id};

use super::filed_once;
use crate::Store;
use crate::db::{FromRow, Id, LockRank, Row, RowLock, Scope, Time, require_id};
use crate::error::StoreError;

struct HeldContainer {
    workspace_id: String,
    visibility: String,
}

impl FromRow for HeldContainer {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            workspace_id: row.id(1)?,
            visibility: row.text(2)?,
        })
    }
}

/// Locks a non-builtin `container_id` under [`LockRank::Container`] (`RowLock::Share`,
/// serializing against `remove_member`'s `NoKeyUpdate`) and verifies `user_id` may file it
/// in `workspace_id` (built-in template, workspace admin, non-guest on an open workspace
/// container, direct member, or team access).
pub(super) async fn hold_and_verify_filing_access(
    scope: &mut Scope<'_>,
    user_id: &str,
    workspace_id: &str,
    container_id: &str,
) -> Result<(), StoreError> {
    // Plain `SELECT` first so PostgreSQL's `org_templates FOR SELECT` policy stays visible:
    // `FOR SHARE` checks write RLS policies and hides system-org built-in templates, which
    // have no `container_members` rows to race with `remove_member`.
    let mut builtin_sql = scope.sql("SELECT is_builtin FROM containers WHERE id = ");
    builtin_sql.bind(Id(container_id));
    let Some(is_builtin_row) = scope.fetch_optional(builtin_sql).await? else {
        return Err(StoreError::not_found(format_args!(
            "container ID={container_id}"
        )));
    };
    if is_builtin_row.bool(0)? {
        return Ok(());
    }

    let mut c_sql = scope.sql("SELECT id, workspace_id, visibility FROM containers WHERE id = ");
    c_sql.bind(Id(container_id));
    let Some(container) = scope
        .first_held::<HeldContainer>(LockRank::Container, c_sql, RowLock::Share)
        .await?
    else {
        return Err(StoreError::not_found(format_args!(
            "container ID={container_id}"
        )));
    };
    if container.workspace_id != workspace_id {
        return Err(StoreError::not_found(format_args!(
            "container ID={container_id}"
        )));
    }
    let mut role_sql = scope.sql("SELECT role FROM workspace_members WHERE workspace_id = ");
    role_sql
        .bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    let ws_role = scope
        .fetch_optional(role_sql)
        .await?
        .map(|row| row.text(0))
        .transpose()?;
    let ws_admin = ws_role.as_deref() == Some(WorkspaceRole::Admin.as_str());
    let open_for_user = container.visibility == ContainerVisibility::Open.as_str()
        && ws_role.as_deref() != Some(WorkspaceRole::Guest.as_str());
    let has_access = ws_admin
        || open_for_user
        || crate::containers::find_member(scope, container_id, user_id)
            .await?
            .is_some()
        || crate::container_team_access::role_for(scope, container_id, user_id)
            .await?
            .is_some();
    if !has_access {
        return Err(StoreError::not_found(format_args!(
            "container ID={container_id}"
        )));
    }
    Ok(())
}

impl Store {
    /// Files `container_id` into `default_category_id` for `user_id` only if the container
    /// still exists in `workspace_id`, `user_id` still holds direct or team-inherited access,
    /// and the user does not already have a sidebar filing for it (`ON CONFLICT DO NOTHING`).
    ///
    /// Acquires `LockRank::Container` (`Share`, serializing against `remove_member`) before
    /// `LockRank::Category` (`NoKeyUpdate`), returning `true` when a new filing row was inserted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn file_container_in_default_category_if_member(
        &self,
        user_id: &str,
        workspace_id: &str,
        container_id: &str,
        default_category_id: &str,
    ) -> Result<bool, StoreError> {
        require_id(user_id)?;
        require_id(workspace_id)?;
        require_id(container_id)?;
        require_id(default_category_id)?;
        self.transaction(async |scope| {
            let mut c_sql = scope.sql("SELECT id FROM containers WHERE id = ");
            c_sql
                .bind(Id(container_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            if scope
                .first_held::<String>(LockRank::Container, c_sql, RowLock::Share)
                .await?
                .is_none()
            {
                return Ok(false);
            }
            let is_member = crate::containers::find_member(scope, container_id, user_id)
                .await?
                .is_some()
                || crate::container_team_access::role_for(scope, container_id, user_id)
                    .await?
                    .is_some();
            if !is_member {
                return Ok(false);
            }
            let mut cat_sql = scope.sql("SELECT id FROM categories WHERE id = ");
            cat_sql
                .bind(Id(default_category_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            if scope
                .first_held::<String>(LockRank::Category, cat_sql, RowLock::NoKeyUpdate)
                .await?
                .is_none()
            {
                return Ok(false);
            }
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO category_containers \
                 (id, user_id, category_id, container_id, created_at, updated_at, sort_order, hidden) \
                 VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&new_id()))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", Id(default_category_id))
                .push_bind(", ", Id(container_id))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(", 0, false) ON CONFLICT ")
                .push(&filed_once(scope))
                .push(" DO NOTHING");
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }
}

/// Cleans up guest favorites and stale `category_containers` filings after removing
/// `user_id`'s direct membership on `container_id`. Preserves sidebar filings while the
/// user still holds team-inherited access on `container_id`.
pub(crate) async fn forget_removed_member(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let workspace_id = crate::containers::get_container(scope, container_id)
        .await?
        .workspace_id;
    crate::favorites::forget_guest_uninvited(scope, &workspace_id, user_id).await?;
    if crate::container_team_access::role_for(scope, container_id, user_id)
        .await?
        .is_none()
    {
        forget_member_of_container(scope, container_id, user_id).await?;
    }
    Ok(())
}

/// Removes every `category_containers` filing of `(user_id, container_id)` after
/// locking the referenced category rows in ascending `id` order ([`LockRank::Category`]).
async fn forget_member_of_container(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut cats_sql =
        scope.sql("SELECT DISTINCT category_id FROM category_containers WHERE user_id = ");
    cats_sql
        .bind(Id(user_id))
        .push_bind(" AND container_id = ", Id(container_id))
        .push(" ORDER BY category_id");
    let category_ids: Vec<String> = scope
        .fetch_all(cats_sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<Vec<_>, _>>()?;
    if category_ids.is_empty() {
        return Ok(());
    }
    let mut lock_sql = scope.sql("SELECT id FROM categories WHERE id IN (");
    lock_sql
        .bind_list(category_ids.iter().map(|id| Id(id)))
        .push(") ORDER BY id");
    let _: Vec<String> = scope
        .all_held(LockRank::Category, lock_sql, RowLock::NoKeyUpdate)
        .await?;
    let mut sql = scope.sql("DELETE FROM category_containers WHERE user_id = ");
    sql.changing_no_access()
        .bind(Id(user_id))
        .push_bind(" AND container_id = ", Id(container_id));
    scope.execute(sql).await?;
    Ok(())
}
