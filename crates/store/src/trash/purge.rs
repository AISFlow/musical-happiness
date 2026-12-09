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

/// Maximum trashed containers purged in a single bounded housekeeping sweep pass.
const PURGE_CONTAINER_BATCH: i64 = 200;

/// Maximum trashed blocks purged in a single bounded housekeeping sweep pass.
const PURGE_BLOCK_BATCH: i64 = 1000;

/// Which boards of the trash [`remove_containers`] removes for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trashed<'a> {
    /// Those past the retention cutoff (fixed or per-organization plan), bounded per pass.
    Due(TrashCutoff),
    /// Those of the workspace, which goes for good.
    OfWorkspace(&'a str),
}

/// Releases files, versions, blob refs, storage usage, and notifications for rows
/// already deleted from `deleted_containers`, optionally folding in other blob deltas
/// (a WebDAV drive's, a catalog's covers) and the bytes they free, by organization, in
/// the same `LockRank::Blob -> LockRank::OrgStorage` pass.
pub(crate) async fn release_deleted_container_rows(
    scope: &mut Scope<'_>,
    containers: &[crate::db::Row],
    org: Option<&'static str>,
    extra_deltas: crate::dav::tree::BlobDeltas,
    extra_freed: Vec<(Option<String>, i64)>,
) -> Result<Purged, StoreError> {
    let records = u64::try_from(containers.len()).unwrap_or(u64::MAX);
    let mut gone = Vec::with_capacity(containers.len());
    let mut files = Vec::new();
    let mut doomed = Vec::new();
    let mut blob_refs = Vec::new();
    let mut file_orgs = Vec::new();
    for row in containers {
        gone.push(row.id(0)?);
        let of_container: StoredFiles = from_json(row, 1, "files")?;
        let org_id = org.map(|_| row.id(2)).transpose()?;
        for file in Vec::<FileRecord>::from(of_container) {
            if let Some(blob_id) = &file.blob_id {
                blob_refs.push((blob_id.clone(), org_id.clone()));
            } else {
                doomed.push((file.path.clone(), org_id.clone()));
            }
            file_orgs.push(org_id.clone());
            files.push(file);
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    let gone_files: Vec<&str> = files.iter().map(|file| file.id.as_str()).collect();
    let forgotten = crate::file_versions::forget(scope, &gone_files).await?;
    blob_refs.extend(forgotten.blob_refs);
    let mut deltas: Vec<_> = blob_refs
        .into_iter()
        .map(|(id, org)| (id, org, -1))
        .collect();
    deltas.extend(extra_deltas);
    let mut freed_by_org: std::collections::BTreeMap<Option<String>, i64> =
        std::collections::BTreeMap::new();
    for (org_id, bytes) in extra_freed {
        if bytes > 0 {
            *freed_by_org.entry(org_id).or_default() += bytes;
        }
    }
    let zeroed_blob_paths =
        crate::blobs::adjust_refs_returning_zeroed_in_tx(scope, &deltas).await?;
    for (file, org_id) in files.iter().zip(file_orgs) {
        let bytes = forgotten
            .bytes_by_file
            .get(&file.id)
            .copied()
            .unwrap_or(file.size);
        *freed_by_org.entry(org_id).or_default() += bytes;
    }
    for (org_id, bytes) in freed_by_org {
        crate::storage_quota::adjust_used_bytes_in_tx(scope, org_id.as_deref(), -bytes).await?;
    }
    told::forget_told_of(scope, Gone::Containers(&gone)).await?;
    Ok(Purged {
        records,
        files,
        zeroed_blob_paths,
    })
}

/// Removes boards from the trash for good and dooms the objects of their files: the
/// one way a board and its files go. What people were told of them goes too. Returns
/// how many went, their file records, and any blob paths whose `ref_count` hit `0`.
pub(crate) async fn remove_containers(
    scope: &mut Scope<'_>,
    which: Trashed<'_>,
) -> Result<Purged, StoreError> {
    let org = loose_objects::org_column(scope);
    let mut sql = scope.sql("DELETE FROM deleted_containers WHERE ");
    match which {
        Trashed::Due(cutoff) => {
            sql.push("id IN (SELECT id FROM deleted_containers WHERE ");
            cutoff.push_expired(
                &mut sql,
                "deleted_containers.org_id",
                "deleted_containers.deleted_at",
            );
            sql.push_bind(
                " ORDER BY deleted_at ASC, id ASC LIMIT ",
                PURGE_CONTAINER_BATCH,
            )
            .push(")");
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
    let left = remove_what_they_left(scope).await?;
    let mut extra_deltas = Vec::new();
    let mut extra_freed = Vec::new();
    collect_sidecar_blobs(scope, which, &mut extra_deltas, &mut extra_freed).await?;
    let mut purged =
        release_deleted_container_rows(scope, &containers, org, extra_deltas, extra_freed).await?;
    purged.records = purged.records.saturating_add(left);
    Ok(purged)
}

/// Gives back the blobs that go with the containers besides their files, in the same
/// pass: a workspace that goes takes its catalog covers, its WebDAV drive and the covers
/// of its pages and boards along; a due purge, the covers whose page or board went.
async fn collect_sidecar_blobs(
    scope: &mut Scope<'_>,
    which: Trashed<'_>,
    deltas: &mut crate::dav::tree::BlobDeltas,
    freed: &mut Vec<(Option<String>, i64)>,
) -> Result<(), StoreError> {
    match which {
        Trashed::OfWorkspace(workspace_id) => {
            let covers = crate::catalogs::release_workspace_covers(scope, workspace_id).await?;
            for (blob, org_id, bytes) in covers {
                deltas.push((blob, org_id.clone(), -1));
                freed.push((org_id, bytes));
            }
            let (of_drive, drive_bytes) =
                crate::dav::tree::take_workspace_tree_in_tx(scope, workspace_id).await?;
            let (of_appearances, appearance_bytes) =
                crate::appearances::take_workspace_appearances_in_tx(scope, workspace_id).await?;
            deltas.extend(of_drive);
            deltas.extend(of_appearances);
            freed.push((None, drive_bytes.saturating_add(appearance_bytes)));
        }
        Trashed::Due(_) => {
            let (of_appearances, appearance_bytes) =
                crate::appearances::take_orphaned_in_tx(scope).await?;
            deltas.extend(of_appearances);
            freed.extend(appearance_bytes);
        }
    }
    Ok(())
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
    /// Content-addressed blob paths whose `ref_count` dropped to `0` (already doomed;
    /// caller should delete from S3/R2 immediately after commit).
    pub zeroed_blob_paths: Vec<String>,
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
        let cutoff = TrashCutoff::observe(self, now, default_retention_millis).await?;
        self.purge_trash_with(cutoff).await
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
        let cutoff = TrashCutoff::observe(self, now, default_retention_millis).await?;
        self.purge_workspace_with(workspace_id, cutoff).await
    }

    pub(crate) async fn purge_workspace_with(
        &self,
        workspace_id: &str,
        cutoff: TrashCutoff,
    ) -> Result<Purged, StoreError> {
        self.transaction(async |scope| {
            // The organization's first, as deleting a board takes it before the board's:
            // with a joining of the workspace that ends meanwhile (`joinings`). Its row
            // alone: an organization no longer in use still has its trash emptied.
            let held_org = org_admin::hold_organization_row(scope).await?;
            // Held against a restoration under way, which then finds nothing to restore.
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
            // Blocks first, so the one pass that releases blobs below also finds the
            // covers of blocks gone in this sweep.
            let mut sql = scope.sql(
                "DELETE FROM deleted_blocks WHERE id IN (SELECT id FROM deleted_blocks WHERE ",
            );
            cutoff.push_expired(
                &mut sql,
                "deleted_blocks.org_id",
                "deleted_blocks.deleted_at",
            );
            sql.push_bind(" ORDER BY deleted_at ASC, id ASC LIMIT ", PURGE_BLOCK_BATCH)
                .push(") RETURNING id");
            let block_records = remove_blocks(scope, sql).await?;
            let mut purged = remove_containers(scope, Trashed::Due(cutoff)).await?;
            purged.records = purged.records.saturating_add(block_records);
            Ok(purged)
        })
        .await
    }
}
