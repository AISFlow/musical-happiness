//! Removing from the trash for good: the boards and blocks whose time is up, or whose
//! workspace goes, with what people were told of them and what the boards left behind.

use fvoci_model::FileRecord;

use super::from_json;
use super::stored::StoredFiles;
use super::told::{self, Gone};
use crate::block_derived;
use crate::db::{Id, Scope, Sql, SqlFragment, Time};
use crate::error::StoreError;
use crate::loose_objects;

/// Which boards of the trash [`remove_containers`] removes for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trashed<'a> {
    /// Those deleted before the time, in milliseconds since the Unix epoch.
    Before(i64),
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
        Trashed::Before(deleted_before) => sql.push_bind("deleted_at < ", Time(deleted_before)),
        Trashed::OfWorkspace(workspace_id) => sql.push_bind("workspace_id = ", Id(workspace_id)),
    };
    sql.push(" RETURNING id, files");
    if let Some(column) = org {
        sql.push([", ", column]);
    }
    let containers = scope.fetch_all(sql).await?;
    let records = u64::try_from(containers.len()).unwrap_or(u64::MAX);
    let mut gone = Vec::with_capacity(containers.len());
    let mut files = Vec::new();
    let mut doomed = Vec::new();
    let mut blob_refs = Vec::new();
    let mut file_orgs = Vec::new();
    for row in &containers {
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
    crate::blobs::dec_refs_in_tx(scope, &blob_refs).await?;
    let mut freed_by_org: std::collections::BTreeMap<Option<String>, i64> =
        std::collections::BTreeMap::new();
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
