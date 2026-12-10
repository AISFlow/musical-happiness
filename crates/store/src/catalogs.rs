//! The taste and place catalogs of a workspace (`catalogs`) and their entries
//! (`catalog_entries`), behind the organization wall.
//!
//! Every write holds, in the order of [`LockRank`], the live workspace, the membership of
//! whoever writes (a member who is no guest, or the owner of the personal space), the
//! catalog, the entry, and then the blobs of covers: so a write never lands in a
//! workspace that went, for a member who left, or in a catalog deleted meanwhile. The
//! one way an entry with a cover goes is a statement that returns its cover, whose
//! reference and bytes are given back in the same transaction ([`covers`]): a cascade
//! never removes one.

mod covers;
mod entries;
mod imports;
mod recap;
mod rows;

use fvoci_model::catalog::{CATALOG_MAX_PER_WORKSPACE, Catalog, CatalogChange, NewCatalog};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

pub(crate) use self::covers::{
    COVER_BYTES_OF_ORG, HeldCover, attach_cover_in_tx, hold_cover_target, release_workspace_covers,
};
use self::rows::{CATALOG_COLUMNS, CATALOG_COUNTS, count};
use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;

/// Whoever writes a workspace's catalogs, as the transaction holds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Writer {
    /// An administrator of the workspace, or the owner of the personal space: deletes
    /// what anybody recorded.
    Admin,
    /// A member who is no guest: deletes what they recorded alone.
    Member,
}

impl Writer {
    /// Refuses one who may not delete what `created_by` made, as if it were not there.
    fn may_delete(self, user_id: &str, created_by: &str, what: &str) -> Result<(), StoreError> {
        if self == Self::Admin || user_id == created_by {
            Ok(())
        } else {
            Err(StoreError::not_found(what))
        }
    }
}

/// Holds the workspace (live, as `workspace_lock`) and the membership of `user_id` in it,
/// and says what they are: a guest, one who is no member, and a workspace or an
/// organization that went are not there ([`StoreError::NotFound`]).
pub(crate) async fn hold_writer(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    workspace_lock: RowLock,
) -> Result<Writer, StoreError> {
    if !is_id(workspace_id) || !is_id(user_id) {
        return Err(StoreError::not_found("workspace"));
    }
    let org = scope.org()?;
    let lock = scope.row_lock(LockRank::Workspace, workspace_id, workspace_lock.of("w"));
    let mut sql = scope.sql("SELECT o.kind = 'personal' AND o.owner_id = ");
    sql.bind(Id(user_id))
        .push(" FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id WHERE w.id = ")
        .bind(Id(workspace_id))
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_lock(lock);
    let Some(owns_the_space) = scope.first::<bool>(sql).await? else {
        return Err(StoreError::not_found("workspace"));
    };
    let key = format!("{workspace_id}:{user_id}");
    let lock = scope.row_lock(LockRank::WorkspaceMembers, &key, RowLock::KeyShare);
    let mut sql = scope.sql("SELECT role FROM workspace_members WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org)
        .push_lock(lock);
    match scope.first::<String>(sql).await?.as_deref() {
        Some("admin") => Ok(Writer::Admin),
        Some("member") => Ok(Writer::Member),
        None if owns_the_space => Ok(Writer::Admin),
        _ => Err(StoreError::not_found("workspace")),
    }
}

/// Holds the catalog of the workspace as `lock`, and returns who made it.
pub(crate) async fn hold_catalog(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    catalog_id: &str,
    lock: RowLock,
) -> Result<String, StoreError> {
    if !is_id(catalog_id) {
        return Err(StoreError::not_found("catalog"));
    }
    let clause = scope.row_lock(LockRank::Catalog, catalog_id, lock);
    let mut sql = scope.sql("SELECT created_by FROM catalogs WHERE id = ");
    sql.bind(Id(catalog_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push_lock(clause);
    scope
        .first::<String>(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("catalog"))
}

/// Reads one catalog of the workspace with its counts.
async fn read_catalog(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    catalog_id: &str,
) -> Result<Catalog, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        CATALOG_COLUMNS,
        " FROM catalogs AS c",
        CATALOG_COUNTS,
    ]);
    sql.push_bind(" WHERE c.id = ", Id(catalog_id))
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.org_id = ", scope.org()?);
    scope.one(sql, "catalog").await
}

/// Makes a catalog in the workspace, last in its order, unless it has as many as it
/// may; the workspace's row is held (`NoKeyUpdate`) by the caller. Returns its
/// identifier.
async fn insert_catalog(
    scope: &mut Scope<'_>,
    (workspace_id, user_id): (&str, &str),
    new: &NewCatalog,
    now: i64,
) -> Result<String, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT count(*), COALESCE(max(sort_order) + 1, 0) FROM catalogs WHERE workspace_id = ",
    );
    sql.bind(Id(workspace_id)).push_bind(" AND org_id = ", org);
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    if count(row.int(0)?, "catalogs.count")? >= CATALOG_MAX_PER_WORKSPACE {
        let mut refused = Refusals::new();
        refused.refuse(
            "title",
            RefusalReason::TooLong,
            format!("a workspace has at most {CATALOG_MAX_PER_WORKSPACE} catalogs"),
        );
        return Err(StoreError::Refused(refused));
    }
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO catalogs (id, workspace_id, created_by, title, icon, category, \
         description, sort_order, created_at, updated_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", new.title.as_str())
        .push_bind(", ", new.icon.as_str())
        .push_bind(", ", new.category.as_str())
        .push_bind(", ", new.description.as_str())
        .push_bind(", ", row.int(1)?)
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(sql).await?;
    Ok(id)
}

impl Store {
    /// Lists the catalogs of a workspace in their order, each with how many entries it
    /// has and how many of them are on the map.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn list_catalogs(&self, workspace_id: &str) -> Result<Vec<Catalog>, StoreError> {
        if !is_id(workspace_id) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                CATALOG_COLUMNS,
                " FROM catalogs AS c",
                CATALOG_COUNTS,
            ]);
            sql.push_bind(" WHERE c.workspace_id = ", Id(workspace_id))
                .push_bind(" AND c.org_id = ", scope.org()?)
                .push(" ORDER BY c.sort_order, c.created_at, c.id");
            scope.all(sql).await
        })
        .await
    }

    /// Reads one catalog of a workspace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a catalog that is not the workspace's.
    pub async fn catalog(
        &self,
        workspace_id: &str,
        catalog_id: &str,
    ) -> Result<Catalog, StoreError> {
        if !is_id(workspace_id) || !is_id(catalog_id) {
            return Err(StoreError::not_found("catalog"));
        }
        self.with_conn(async |scope| read_catalog(scope, workspace_id, catalog_id).await)
            .await
    }

    /// Makes a catalog in a workspace on behalf of `user_id`, last in its order. The
    /// workspace's row is held against another being made meanwhile, so that it never
    /// has more than [`CATALOG_MAX_PER_WORKSPACE`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a workspace that is not there for the user as
    /// a writer, and [`StoreError::Refused`] when it has as many catalogs as it may.
    pub async fn create_catalog(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewCatalog,
        now: i64,
    ) -> Result<Catalog, StoreError> {
        self.transaction(async |scope| {
            hold_writer(scope, workspace_id, user_id, RowLock::NoKeyUpdate).await?;
            let id = insert_catalog(scope, (workspace_id, user_id), new, now).await?;
            read_catalog(scope, workspace_id, &id).await
        })
        .await
    }

    /// Changes a catalog of a workspace on behalf of `user_id`, a writer of it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a catalog or a workspace that is not there
    /// for the user as a writer.
    pub async fn update_catalog(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
        change: &CatalogChange,
        now: i64,
    ) -> Result<Catalog, StoreError> {
        self.transaction(async |scope| {
            hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            hold_catalog(scope, workspace_id, catalog_id, RowLock::NoKeyUpdate).await?;
            let mut sql = scope.sql("UPDATE catalogs SET updated_at = ");
            sql.bind(Time(now));
            if let Some(title) = &change.title {
                sql.push_bind(", title = ", title.as_str());
            }
            if let Some(category) = change.category {
                sql.push_bind(", category = ", category.as_str());
            }
            if let Some(icon) = &change.icon {
                sql.push_bind(", icon = ", icon.as_str());
            }
            if let Some(description) = &change.description {
                sql.push_bind(", description = ", description.as_str());
            }
            if let Some(sort_order) = change.sort_order {
                sql.push_bind(", sort_order = ", sort_order);
            }
            sql.push_bind(" WHERE id = ", Id(catalog_id))
                .push_bind(" AND org_id = ", scope.org()?);
            scope.execute(sql).await?;
            read_catalog(scope, workspace_id, catalog_id).await
        })
        .await
    }

    /// Deletes a catalog and every entry of it on behalf of `user_id`: its maker or an
    /// administrator of the workspace. The covers of the entries are given back: their
    /// references counted down, their bytes no longer counted against the organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a catalog that is not there for the user, or
    /// that they may not delete.
    pub async fn delete_catalog(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let writer = hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            let created_by = hold_catalog(scope, workspace_id, catalog_id, RowLock::Update).await?;
            writer.may_delete(user_id, &created_by, "catalog")?;
            let mut sql = scope.sql("DELETE FROM catalog_entries AS e WHERE e.catalog_id = ");
            sql.bind(Id(catalog_id))
                .push_bind(" AND e.org_id = ", scope.org()?);
            covers::delete_returning_covers(scope, sql).await?;
            let mut sql = scope.sql("DELETE FROM catalogs WHERE id = ");
            sql.bind(Id(catalog_id))
                .push_bind(" AND org_id = ", scope.org()?);
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }
}
