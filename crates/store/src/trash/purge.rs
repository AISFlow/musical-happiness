//! Removing from the trash for good: the boards and blocks whose time is up, or whose
//! workspace goes, with what people were told of them and what the boards left behind.

use fvoci_model::FileRecord;

use super::from_json;
use super::stored::StoredFiles;
use super::told::{self, Gone};
use crate::Store;
use crate::block_derived;
use crate::db::{Id, LockRank, RowLock, Scope, Sql, SqlFragment};
use crate::entitlements::TrashCutoff;
use crate::error::StoreError;
use crate::loose_objects;
use crate::org_admin;

/// Which boards of the trash [`remove_containers`] removes for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trashed<'a> {
    /// Those past the retention cutoff (fixed or per-organization plan).
    Due(TrashCutoff),
    /// Those of the workspace, which goes for good.
    OfWorkspace(&'a str),
}

/// Removes boards from the trash for good and dooms the objects of their files: the
/// one way a board and its files go. What people were told of them goes too. Returns
/// how many went, and their file records.
pub(crate) async fn remove_containers(
    scope: &mut Scope<'_>,
    which: Trashed<'_>,
) -> Result<Purged, StoreError> {
    // One statement decides and deletes: a board restored meanwhile is not deleted, and
    // so its files are not doomed.
    let org = loose_objects::org_column(scope);
    let mut sql = scope.sql("DELETE FROM deleted_containers WHERE ");
    match which {
        Trashed::Due(cutoff) => {
            cutoff.push_expired(
                &mut sql,
                "deleted_containers.org_id",
                "deleted_containers.deleted_at",
            );
        }
        Trashed::OfWorkspace(workspace_id) => {
            sql.push_bind("workspace_id = ", Id(workspace_id));
        }
    }
    sql.push(" RETURNING id, files");
    if let Some(column) = org {
        sql.push([", ", column]);
    }
    let containers = scope.fetch_all(sql).await?;
    let records = u64::try_from(containers.len()).unwrap_or(u64::MAX);
    let mut gone = Vec::with_capacity(containers.len());
    let mut files = Vec::new();
    let mut doomed = Vec::new();
    for row in &containers {
        gone.push(row.id(0)?);
        let of_container: StoredFiles = from_json(row, 1, "files")?;
        let org_id = org.map(|_| row.id(2)).transpose()?;
        for file in Vec::<FileRecord>::from(of_container) {
            // Nothing else says where the file is once the board is gone.
            doomed.push((file.path.clone(), org_id.clone()));
            files.push(file);
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    let gone_files: Vec<&str> = files.iter().map(|file| file.id.as_str()).collect();
    crate::file_versions::forget(scope, &gone_files).await?;
    told::forget_told_of(scope, Gone::Containers(&gone)).await?;
    Ok(Purged { records, files })
}

/// Runs `sql`, a statement that removes blocks from the trash for good and returns
/// their identifiers, and forgets what people were told of them. Returns how many went.
pub(super) async fn remove_blocks(scope: &mut Scope<'_>, sql: Sql) -> Result<u64, StoreError> {
    let gone = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<Vec<String>, _>>()?;
    told::forget_told_of(scope, Gone::Blocks(&gone)).await?;
    Ok(u64::try_from(gone.len()).unwrap_or(u64::MAX))
}

/// Removes what boards that went for good leave behind: the blocks deleted on their
/// own from them, what those showed and the texts of their comments. Returns how many
/// blocks went.
pub(crate) async fn remove_what_they_left(scope: &mut Scope<'_>) -> Result<u64, StoreError> {
    // A block that was deleted on its own while its board existed has nothing to come
    // back to once the board is neither there nor in the trash of the block's
    // organization.
    let mut orphans = SqlFragment::of(&[
        "DELETE FROM deleted_blocks WHERE NOT EXISTS (SELECT 1 FROM containers b \
         WHERE b.id = deleted_blocks.container_id",
    ]);
    orphans
        .push_fragment(&scope.same_organization(&[("b", "deleted_blocks")]))
        .push(") AND NOT EXISTS (SELECT 1 FROM deleted_containers d WHERE d.id = deleted_blocks.container_id")
        .push_fragment(&scope.same_organization(&[("d", "deleted_blocks")]))
        .push(") RETURNING id");
    let sql = scope.sql(&orphans);
    let records = remove_blocks(scope, sql).await?;
    block_derived::forget_gone_blocks(scope).await?;
    crate::course_meetings::forget_gone_containers(scope).await?;
    crate::course_exams::forget_gone_containers(scope).await?;
    crate::course_schedules::forget_gone_containers(scope).await?;
    Ok(records)
}
/// What a purge of the trash removed for good.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Purged {
    /// How many boards and blocks went.
    pub records: u64,
    /// The file records of the boards that went. Their objects are doomed.
    pub files: Vec<FileRecord>,
}

impl Store {
    /// Removes for good trashed boards and blocks whose retention has elapsed at `now`
    /// (milliseconds since the Unix epoch). Uses `default_retention_millis` when
    /// entitlements are off, and each organization's resolved `trash_retention_days`
    /// when entitlements are on (`NULL` = indefinite, never purged).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is removed then.
    pub async fn purge_trash_due(
        &self,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Purged, StoreError> {
        let cutoff = TrashCutoff::for_mode(self.entitlement_mode(), now, default_retention_millis);
        self.purge_trash_with(cutoff).await
    }

    /// Lists `(org_id, workspace_id)` pairs of trashed workspaces whose retention has
    /// elapsed at `now` (using `default_retention_millis` when plans are off, or each
    /// organization's resolved `trash_retention_days` when plans are on).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn workspaces_to_purge_due(
        &self,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let cutoff = TrashCutoff::for_mode(self.entitlement_mode(), now, default_retention_millis);
        self.workspaces_to_purge_with(cutoff).await
    }

    /// Removes for good one trashed workspace of the handle's organization if its
    /// retention has elapsed at `now` (using `default_retention_millis` when plans are
    /// off, or the organization's resolved `trash_retention_days` when plans are on).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is removed then.
    pub async fn purge_workspace_due(
        &self,
        workspace_id: &str,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Purged, StoreError> {
        let cutoff = TrashCutoff::for_mode(self.entitlement_mode(), now, default_retention_millis);
        self.purge_workspace_with(workspace_id, cutoff).await
    }

    pub(crate) async fn workspaces_to_purge_with(
        &self,
        cutoff: TrashCutoff,
    ) -> Result<Vec<(String, String)>, StoreError> {
        #[expect(clippy::disallowed_methods, reason = "lists trashed workspaces")]
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT org_id, id FROM workspaces WHERE is_system = false \
                     AND deleted_at IS NOT NULL AND ",
                );
                cutoff.push_expired(&mut sql, "workspaces.org_id", "workspaces.deleted_at");
                sql.push(" ORDER BY org_id, id");
                scope.all(sql).await
            })
            .await
    }

    pub(crate) async fn purge_workspace_with(
        &self,
        workspace_id: &str,
        cutoff: TrashCutoff,
    ) -> Result<Purged, StoreError> {
        self.transaction(async |scope| {
            let held_org = org_admin::hold_organization_row(scope).await?;
            let mut sql = scope.sql("SELECT id FROM workspaces WHERE id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" AND deleted_at IS NOT NULL AND ");
            cutoff.push_expired(&mut sql, "workspaces.org_id", "workspaces.deleted_at");
            sql.push_lock(scope.row_lock(LockRank::Workspace, workspace_id, RowLock::Update));
            if !scope.exists(sql).await? {
                return Ok(Purged::default());
            }
            org_admin::remove_workspace(scope, held_org, workspace_id).await
        })
        .await
    }

    pub(super) async fn purge_trash_with(&self, cutoff: TrashCutoff) -> Result<Purged, StoreError> {
        self.transaction(async |scope| {
            let mut purged = remove_containers(scope, Trashed::Due(cutoff)).await?;
            let mut sql = scope.sql("DELETE FROM deleted_blocks WHERE ");
            cutoff.push_expired(
                &mut sql,
                "deleted_blocks.org_id",
                "deleted_blocks.deleted_at",
            );
            sql.push(" RETURNING id");
            purged.records += remove_blocks(scope, sql).await?;
            purged.records += remove_what_they_left(scope).await?;
            Ok(purged)
        })
        .await
    }
}
