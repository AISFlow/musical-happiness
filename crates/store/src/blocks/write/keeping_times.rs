//! The boards and blocks of an import made with the times they came with: the notes of
//! an export keep when they were made and last changed where they were written.

use super::super::{Id, Scope, StoreError};
use crate::db::Time;

/// The most blocks whose times one statement of [`keep_times`] writes: three placeholders
/// each, far under the 65,535 a statement of PostgreSQL may have.
const TIMES_PER_STATEMENT: usize = 1_000;

/// When a block was made and last changed where it came from, in milliseconds since the
/// Unix epoch.
#[derive(Debug, Clone, Copy)]
struct CameWith<'a> {
    id: &'a str,
    created_at: i64,
    updated_at: i64,
}

impl crate::Store {
    /// Makes the boards and blocks of `made`, with `files` committed beforehand, as
    /// [`crate::Store::create_containers`] does them, and in the same transaction gives
    /// each block that came with a time of its own (`created_at`, as the notes of an
    /// export do) the times it came with, held to what can be: neither after the
    /// transaction's time nor changed before made. The blocks of `made` are left with the
    /// times stored.
    ///
    /// # Errors
    ///
    /// The errors of [`crate::Store::create_containers`], and
    /// [`StoreError::TimeOutOfRange`] for a time PostgreSQL does not hold; nothing is made
    /// then.
    pub async fn create_containers_keeping_times(
        &self,
        made: &mut fvoci_model::ContainersAndBlocks,
        files: &[fvoci_model::FileRecord],
        user_id: &str,
    ) -> Result<Vec<fvoci_model::ContainerMember>, StoreError> {
        for file in files {
            crate::files::check_new_path(&file.path)?;
        }
        let came_with: Vec<(String, i64, i64)> = made
            .blocks
            .iter()
            .filter(|block| block.created_at > 0)
            .map(|block| (block.id.clone(), block.created_at, block.updated_at))
            .collect();
        let (members, now) = self
            .transaction(async |scope| {
                let new = crate::NewContainers::whole(made).recording_committed_blobs(files);
                let members =
                    crate::containers_and_blocks::create_whole(scope, new, user_id).await?;
                let now = scope.now_millis();
                let times = came_with.iter().map(|(id, created_at, updated_at)| {
                    let created_at = (*created_at).min(now);
                    let updated_at = (*updated_at).clamp(created_at, now);
                    CameWith {
                        id,
                        created_at,
                        updated_at,
                    }
                });
                keep_times(scope, &times.collect::<Vec<_>>()).await?;
                Ok((members, now))
            })
            .await?;
        let came: std::collections::HashMap<&str, (i64, i64)> = came_with
            .iter()
            .map(|(id, created_at, updated_at)| (id.as_str(), (*created_at, *updated_at)))
            .collect();
        for block in &mut made.blocks {
            if let Some(&(created_at, updated_at)) = came.get(block.id.as_str()) {
                block.created_at = created_at.min(now);
                block.updated_at = updated_at.clamp(block.created_at, now);
            }
        }
        Ok(members)
    }
}

/// Writes over the times of the blocks of `times` the times they came with.
async fn keep_times(scope: &mut Scope<'_>, times: &[CameWith<'_>]) -> Result<(), StoreError> {
    for chunk in times.chunks(TIMES_PER_STATEMENT) {
        let mut sql = scope.sql(
            "UPDATE blocks AS b SET created_at = v.created_at, updated_at = v.updated_at \
             FROM (VALUES ",
        );
        // When a block was made says nothing of who may see it.
        sql.changing_no_access();
        for (index, kept) in chunk.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(kept.id))
                .push_bind("::uuid, ", Time(kept.created_at))
                .push_bind("::timestamptz, ", Time(kept.updated_at))
                .push("::timestamptz)");
        }
        sql.push(") AS v (id, created_at, updated_at) WHERE b.id = v.id");
        scope.execute(sql).await?;
    }
    Ok(())
}
