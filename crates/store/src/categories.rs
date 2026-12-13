//! Sidebar categories: a user's named groups of boards within a workspace.
//!
//! A category is a row while it exists. Deleting one removes the row, and with it the
//! filing of boards under it.

use std::collections::HashSet;

use fvoci_model::{Category, CategoryPatch, CategoryType};

use crate::Store;
use crate::db::{FromRow, Id, LockRank, Row, RowLock, Scope, Time};
use crate::error::StoreError;

/// The distance between the sort orders of consecutive categories. Categories are listed
/// by ascending sort order, so it is also how far a new category pushes the others down.
const CATEGORY_SORT_ORDER_GAP: i64 = 10;

/// Outcome of [`Store::patch_category`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryPatchOutcome {
    /// Category name changed and was persisted.
    Updated(Category),
    /// Patch made no change (empty patch, system category, or identical trimmed name).
    Unchanged(Category),
}

impl CategoryPatchOutcome {
    /// Returns the category regardless of whether it changed.
    #[must_use]
    pub fn into_category(self) -> Category {
        match self {
            Self::Updated(category) | Self::Unchanged(category) => category,
        }
    }
}

/// The columns of a category, in the order [`Category::from_row`] reads them.
const CATEGORY_COLUMNS: &str = "id, name, user_id, workspace_id, created_at, updated_at, \
                                sort_order, type";

impl Store {
    /// Returns the category with the given identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such category and
    /// [`StoreError::Corrupt`] if its stored type is not one this server knows.
    pub async fn get_category(&self, id: &str) -> Result<Category, StoreError> {
        self.with_conn(async |scope| get_category(scope, id).await)
            .await
    }

    /// Returns the categories of a user in a workspace, by ascending sort order; those with
    /// equal sort orders come oldest first, then by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] if the stored type of one of them is not one this
    /// server knows, and [`StoreError::Database`] if the query fails.
    pub async fn get_user_categories(
        &self,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<Vec<Category>, StoreError> {
        self.with_conn(async |scope| get_user_categories(scope, user_id, workspace_id).await)
            .await
    }

    /// Stores `category` as given and moves every category of its user and workspace down by
    /// one place, so that a category created with sort order zero ends up first.
    ///
    /// The category is not validated and its `sorting` is not stored. The category itself
    /// is among those moved down: it is stored with a sort order ten higher than given.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails, for instance because the
    /// identifier is taken; nothing is written in that case.
    pub async fn create_category(&self, category: &Category) -> Result<(), StoreError> {
        self.transaction(async |scope| create_category(scope, category).await)
            .await
    }

    /// Deletes a category of a user in a workspace. The boards filed under it are filed under
    /// nothing afterwards.
    ///
    /// Deleting a category that does not exist, or belongs to another user or workspace,
    /// succeeds and changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn delete_category(
        &self,
        category_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<(), StoreError> {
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
    /// filings into `default_category_id` and deletes `category_id`, holding both category
    /// rows in ascending `id` order so concurrent filings cannot be lost to `ON DELETE CASCADE`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `default_category_id` does not exist for
    /// `user_id` in `workspace_id`, and [`StoreError::Database`] if a statement fails.
    pub async fn delete_category_moving_to_default(
        &self,
        category_id: &str,
        default_category_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<(), StoreError> {
        if category_id == default_category_id {
            return Ok(());
        }
        self.transaction(async |scope| {
            let mut lock_sql = scope.sql("SELECT id FROM categories WHERE id IN (");
            lock_sql
                .bind_list([Id(category_id), Id(default_category_id)])
                .push_bind(") AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push(" ORDER BY id");
            let held: Vec<String> = scope
                .all_held(LockRank::Category, lock_sql, RowLock::Update)
                .await?;
            if !held.iter().any(|id| id == category_id) {
                return Ok(());
            }
            if !held.iter().any(|id| id == default_category_id) {
                return Err(StoreError::not_found(format_args!(
                    "category ID={default_category_id}"
                )));
            }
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
                .push(" AND NOT c.is_builtin)");
            scope.execute(move_sql).await?;
            let mut delete_sql = scope.sql("DELETE FROM categories WHERE id = ");
            delete_sql
                .bind(Id(category_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            scope.execute(delete_sql).await?;
            Ok(())
        })
        .await
    }

    /// Partially updates `name` of a user's category in `workspace_id` in a single
    /// transaction, returning whether the row changed. System categories and no-op
    /// patches return [`CategoryPatchOutcome::Unchanged`] without issuing an `UPDATE`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the category does not exist or belongs to
    /// another user or workspace, and [`StoreError::InvalidCategory`] if the resulting
    /// category fails validation.
    pub async fn patch_category(
        &self,
        workspace_id: &str,
        category_id: &str,
        user_id: &str,
        patch: &CategoryPatch,
    ) -> Result<CategoryPatchOutcome, StoreError> {
        self.transaction(async |scope| {
            let mut lock_sql =
                scope.sql(["SELECT ", CATEGORY_COLUMNS, " FROM categories WHERE id = "]);
            lock_sql.bind(Id(category_id));
            let mut category: Category = scope
                .first_held(LockRank::Category, lock_sql, RowLock::NoKeyUpdate)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("category ID={category_id}")))?;
            if category.workspace_id != workspace_id || category.user_id != user_id {
                return Err(StoreError::not_found(format_args!(
                    "category ID={category_id}"
                )));
            }
            if category.category_type == CategoryType::System {
                return Ok(CategoryPatchOutcome::Unchanged(category));
            }
            let Some(name) = &patch.name else {
                return Ok(CategoryPatchOutcome::Unchanged(category));
            };
            let trimmed = name.trim();
            if trimmed == category.name {
                category.validate()?;
                return Ok(CategoryPatchOutcome::Unchanged(category));
            }
            category.name = trimmed.to_owned();
            category.updated_at = scope.now_millis();
            category.validate()?;
            let mut sql = scope.sql("UPDATE categories SET updated_at = ");
            sql.bind(Time(category.updated_at))
                .push_bind(", name = ", &category.name)
                .push_bind(" WHERE id = ", Id(&category.id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push(" RETURNING ")
                .push(CATEGORY_COLUMNS);
            scope
                .first(sql)
                .await?
                .map(CategoryPatchOutcome::Updated)
                .ok_or_else(|| StoreError::not_found(format_args!("category ID={category_id}")))
        })
        .await
    }

    /// Gives the categories of a user in a workspace the sort orders 0, 10, 20 and so on, in
    /// the order of their identifiers in `new_order`, and returns `new_order`.
    ///
    /// Categories of the user and workspace that `new_order` does not name keep their sort
    /// order, and identifiers that are not categories of the user and workspace are ignored. An empty order changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::DuplicateReorderId`] if `new_order` contains duplicate IDs,
    /// and [`StoreError::Database`] if the statement fails.
    pub async fn reorder_categories(
        &self,
        user_id: &str,
        workspace_id: &str,
        new_order: Vec<String>,
    ) -> Result<Vec<String>, StoreError> {
        let mut seen = HashSet::with_capacity(new_order.len());
        for category_id in &new_order {
            if !seen.insert(category_id.as_str()) {
                return Err(StoreError::DuplicateReorderId(category_id.clone()));
            }
        }
        self.transaction(async |scope| {
            if new_order.is_empty() {
                return Ok(());
            }
            lock_user_categories(scope, user_id, workspace_id, RowLock::NoKeyUpdate).await?;
            let mut sql = scope.sql("UPDATE categories SET sort_order = CASE id");
            // From the first gap, not from 0: a new category is put at 0, before them all.
            let sort_orders = (1..).map(|position: i64| position * CATEGORY_SORT_ORDER_GAP);
            for (sort_order, category_id) in sort_orders.zip(&new_order) {
                sql.push_bind(" WHEN ", Id(category_id))
                    .push_bind(" THEN ", sort_order);
            }
            sql.push(" ELSE sort_order END")
                .push_bind(" WHERE user_id = ", Id(user_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            scope.execute(sql).await?;
            Ok(())
        })
        .await?;
        Ok(new_order)
    }
}

/// Reads the `type` column. The schema lets it hold the two types only.
fn category_type_from_column(value: &str) -> Result<CategoryType, StoreError> {
    [CategoryType::System, CategoryType::Custom]
        .into_iter()
        .find(|category_type| category_type.as_str() == value)
        .ok_or_else(|| StoreError::Corrupt {
            column: "type",
            reason: format!("unknown category type {value:?}"),
        })
}

impl FromRow for Category {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Category {
            id: row.id(0)?,
            name: row.text(1)?,
            user_id: row.id(2)?,
            workspace_id: row.id(3)?,
            created_at: row.time(4)?,
            updated_at: row.time(5)?,
            // A category that exists is not deleted.
            deleted_at: None,
            sort_order: row.int(6)?,
            category_type: category_type_from_column(&row.text(7)?)?,
        })
    }
}

pub(crate) async fn get_category(scope: &mut Scope<'_>, id: &str) -> Result<Category, StoreError> {
    let mut sql = scope.sql(["SELECT ", CATEGORY_COLUMNS, " FROM categories WHERE id = "]);
    sql.bind(Id(id));
    scope.one(sql, format!("category ID={id}")).await
}

pub(crate) async fn get_user_categories(
    scope: &mut Scope<'_>,
    user_id: &str,
    workspace_id: &str,
) -> Result<Vec<Category>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        CATEGORY_COLUMNS,
        " FROM categories WHERE user_id = ",
    ]);
    sql.bind(Id(user_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push(" ORDER BY sort_order, created_at, id");
    scope.all(sql).await
}

/// Holds every category row of `(user_id, workspace_id)` in ascending `id` order so
/// concurrent creates, reorders, and deletes never deadlock on arbitrary heap scan order.
async fn lock_user_categories(
    scope: &mut Scope<'_>,
    user_id: &str,
    workspace_id: &str,
    lock: RowLock,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT id FROM categories WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push(" ORDER BY id");
    scope.all_held(LockRank::Category, sql, lock).await
}

pub(crate) async fn create_category(
    scope: &mut Scope<'_>,
    category: &Category,
) -> Result<(), StoreError> {
    lock_user_categories(
        scope,
        &category.user_id,
        &category.workspace_id,
        RowLock::NoKeyUpdate,
    )
    .await?;
    let mut sql = scope.sql(
        "INSERT INTO categories (id, name, user_id, workspace_id, created_at, updated_at, \
         sort_order, type) VALUES (",
    );
    sql.bind(Id(&category.id))
        .push_bind(", ", &category.name)
        .push_bind(", ", Id(&category.user_id))
        .push_bind(", ", Id(&category.workspace_id))
        .push_bind(", ", Time(category.created_at))
        .push_bind(", ", Time(category.updated_at))
        .push_bind(", ", category.sort_order)
        .push_bind(", ", category.category_type.as_str())
        .push(")");
    scope.execute(sql).await?;

    // The row inserted above matches this statement too, so the new category moves down
    // with the existing ones and keeps its place relative to them.
    let mut sql = scope.sql("UPDATE categories SET sort_order = sort_order + ");
    sql.bind(CATEGORY_SORT_ORDER_GAP)
        .push_bind(" WHERE user_id = ", Id(&category.user_id))
        .push_bind(" AND workspace_id = ", Id(&category.workspace_id));
    scope.execute(sql).await?;
    Ok(())
}
