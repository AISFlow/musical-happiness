//! Transactional deletion of sidebar categories and atomic filing relocation.

use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope, Time, require_id};
use crate::error::StoreError;

/// Filings affected when [`Store::delete_category_moving_to_default`] atomically deletes a
/// category and moves its workspace-local filings to the user's default category.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletedCategoryMoves {
    /// Containers moved into `default_category_id` within the same workspace.
    pub moved: Vec<String>,
    /// Legacy cross-workspace `(container_id, workspace_id)` pairs that were filed in the
    /// deleted category and should be filed into their own workspace's default category.
    pub elsewhere: Vec<(String, String)>,
}

impl Store {
    /// Deletes a category of a user in a workspace. The boards filed under it are filed under
    /// nothing afterwards.
    ///
    /// Deleting a category that does not exist, or belongs to another user or workspace,
    /// succeeds and changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if an identifier is malformed, and
    /// [`StoreError::Database`] if the statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn delete_category(
        &self,
        category_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<(), StoreError> {
        require_id(category_id)?;
        require_id(user_id)?;
        require_id(workspace_id)?;
        self.transaction(async |scope| {
            let mut lock_sql = scope.sql("SELECT id FROM categories WHERE id = ");
            lock_sql
                .bind(Id(category_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            if scope
                .first_held::<String>(LockRank::Category, lock_sql, RowLock::Update)
                .await?
                .is_none()
            {
                return Ok(());
            }
            let mut sql = scope.sql("DELETE FROM categories WHERE id = ");
            sql.bind(Id(category_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Atomically moves `category_id`'s workspace-local (and built-in template) container
    /// filings into `default_category_id` and deletes `category_id`, locking both category
    /// rows in ascending `id` order (`Update` on the deleted category, `NoKeyUpdate` on the
    /// destination default category so foreign-key `KEY SHARE` checks never deadlock).
    ///
    /// Returns the moved workspace-local container IDs and any legacy cross-workspace
    /// `(container_id, workspace_id)` pairs that were filed in `category_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if any identifier is malformed,
    /// [`StoreError::NotFound`] if `default_category_id` does not exist for
    /// `user_id` in `workspace_id`, and [`StoreError::Database`] if a statement fails.
    pub async fn delete_category_moving_to_default(
        &self,
        category_id: &str,
        default_category_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<DeletedCategoryMoves, StoreError> {
        require_id(category_id)?;
        require_id(default_category_id)?;
        require_id(user_id)?;
        require_id(workspace_id)?;
        if category_id == default_category_id {
            return Ok(DeletedCategoryMoves::default());
        }
        self.transaction(async |scope| {
            let (has_source, has_default) = lock_delete_pair(
                scope,
                category_id,
                default_category_id,
                user_id,
                workspace_id,
            )
            .await?;
            if !has_source {
                return Ok(DeletedCategoryMoves::default());
            }
            if !has_default {
                return Err(StoreError::not_found(format_args!(
                    "category ID={default_category_id}"
                )));
            }
            let elsewhere = elsewhere_filings(scope, category_id, user_id, workspace_id).await?;
            let now = scope.now_millis();
            let mut move_sql = scope.sql("UPDATE category_containers AS cc SET category_id = ");
            move_sql
                .bind(Id(default_category_id))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE cc.category_id = ", Id(category_id))
                .push_bind(" AND cc.user_id = ", Id(user_id))
                .push_bind(
                    " AND NOT EXISTS (SELECT 1 FROM containers AS c WHERE c.id = cc.container_id \
                     AND c.workspace_id <> ",
                    Id(workspace_id),
                )
                .push(" AND NOT c.is_builtin) RETURNING cc.container_id");
            let moved: Vec<String> = scope
                .fetch_all(move_sql)
                .await?
                .iter()
                .map(|row| row.id(0))
                .collect::<Result<Vec<_>, _>>()?;
            let mut delete_sql = scope.sql("DELETE FROM categories WHERE id = ");
            delete_sql
                .bind(Id(category_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            scope.execute(delete_sql).await?;
            Ok(DeletedCategoryMoves { moved, elsewhere })
        })
        .await
    }
}

/// Locks `category_id` (`Update`) and `default_category_id` (`NoKeyUpdate`) in ascending
/// `id` order under [`LockRank::Category`] so deletes never invert locks or deadlock against
/// foreign-key `KEY SHARE` checks on `default_category_id`.
async fn lock_delete_pair(
    scope: &mut Scope<'_>,
    category_id: &str,
    default_category_id: &str,
    user_id: &str,
    workspace_id: &str,
) -> Result<(bool, bool), StoreError> {
    let ordered = if category_id < default_category_id {
        [
            (category_id, RowLock::Update),
            (default_category_id, RowLock::NoKeyUpdate),
        ]
    } else {
        [
            (default_category_id, RowLock::NoKeyUpdate),
            (category_id, RowLock::Update),
        ]
    };
    let (mut has_source, mut has_default) = (false, false);
    for (id, lock) in ordered {
        let mut lock_sql = scope.sql("SELECT id FROM categories WHERE id = ");
        lock_sql
            .bind(Id(id))
            .push_bind(" AND user_id = ", Id(user_id))
            .push_bind(" AND workspace_id = ", Id(workspace_id));
        if scope
            .first_held::<String>(LockRank::Category, lock_sql, lock)
            .await?
            .is_some()
        {
            if id == category_id {
                has_source = true;
            } else {
                has_default = true;
            }
        }
    }
    Ok((has_source, has_default))
}

/// Returns legacy cross-workspace `(container_id, workspace_id)` filings currently held in
/// `category_id` so the caller can re-file them in their own workspaces after deletion.
async fn elsewhere_filings(
    scope: &mut Scope<'_>,
    category_id: &str,
    user_id: &str,
    workspace_id: &str,
) -> Result<Vec<(String, String)>, StoreError> {
    let mut sql = scope.sql(
        "SELECT cc.container_id, c.workspace_id \
         FROM category_containers AS cc \
         JOIN containers AS c ON c.id = cc.container_id \
         WHERE cc.category_id = ",
    );
    sql.bind(Id(category_id))
        .push_bind(" AND cc.user_id = ", Id(user_id))
        .push_bind(" AND c.workspace_id <> ", Id(workspace_id))
        .push(" AND NOT c.is_builtin ORDER BY cc.container_id");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.id(0)?, row.id(1)?)))
        .collect()
}
