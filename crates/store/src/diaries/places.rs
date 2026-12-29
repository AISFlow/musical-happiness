//! Where a diary may be and the room it has: a diary is of a user's own space, a space
//! holds so many, and a diary so many entries.

use fvoci_model::{
    Block, BlockError, Container, ContainerError, ContainerKind, DIARIES_PER_SPACE, OrgKind,
};

use crate::db::{Id, RowLock, Scope};
use crate::trash::from_json;
use crate::{Store, StoreError, containers, directory, workspace_membership};

impl Store {
    /// Checks that `coming` more diaries may be made in the workspace, as each is
    /// checked when it is made: for what makes several at once and would be left with
    /// some of them, asked before the first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidContainer`] if the workspace is not of a user's own
    /// space ([`ContainerError::DiaryOffOwnSpace`]) or would have more diaries than a
    /// space may ([`ContainerError::TooManyDiaries`]).
    pub async fn check_room_for_diaries(
        &self,
        workspace_id: &str,
        coming: u32,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| check_space(scope, workspace_id, coming).await)
            .await
    }
}

/// Checks that the diary of `entry`, which is held, has room for one more entry.
pub(super) async fn check_room(
    scope: &mut Scope<'_>,
    entry: &Block,
    limit: u32,
) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("SELECT CAST(COUNT(*) AS BIGINT) FROM diary_days WHERE container_id = ");
    sql.bind(Id(&entry.container_id));
    let entries: i64 = scope.first(sql).await?.unwrap_or(0);
    if entries >= i64::from(limit) {
        return Err(StoreError::InvalidBlock {
            id: entry.id.clone(),
            source: BlockError::TooManyEntries { limit },
        });
    }
    Ok(())
}

/// The oldest diary of the workspace, if it has one.
pub(super) async fn oldest_diary(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<Option<Container>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        containers::CONTAINER_SELECT_B,
        " FROM containers AS b WHERE b.workspace_id = ",
    ]);
    sql.bind(Id(workspace_id))
        .push_bind(" AND b.kind = ", ContainerKind::Diary.as_str())
        .push(containers::OLDEST_CONTAINER_FIRST)
        .push(" LIMIT 1");
    Ok(containers::fetch_containers(scope, sql).await?.pop())
}

/// Checks that a diary that is about to be among the containers may be: its workspace
/// is of a user's own space, and has fewer diaries than a space may have
/// ([`DIARIES_PER_SPACE`]). Asked wherever a container's row is put down, a new one and
/// one that comes back from the trash, with the workspace held from before its diaries
/// are counted. Nothing is asked of a container of another kind.
pub(crate) async fn check_place(
    scope: &mut Scope<'_>,
    container: &Container,
) -> Result<(), StoreError> {
    if container.kind != ContainerKind::Diary {
        return Ok(());
    }
    check_space(scope, &container.workspace_id, 1).await
}

/// Checks that `coming` more diaries may be in the workspace: it is of a user's own
/// space, and with them it has no more diaries than a space may have. The workspace is
/// held from before its diaries are counted.
async fn check_space(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    coming: u32,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT o.kind FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id \
         WHERE w.id = ",
    );
    sql.bind(Id(workspace_id));
    // One diary is put down in a workspace at a time: the count below is of what
    // is there when this one is.
    sql.push_lock(scope.row_lock(
        crate::db::LockRank::Workspace,
        workspace_id,
        RowLock::NoKeyUpdate.of("w"),
    ));
    let of_own_space = match scope.fetch_optional(sql).await? {
        Some(row) => directory::org_kind(&row, 0)? == OrgKind::Personal,
        None => false,
    };
    if !of_own_space {
        return Err(ContainerError::DiaryOffOwnSpace.into());
    }
    let mut sql =
        scope.sql("SELECT CAST(COUNT(*) AS BIGINT) FROM containers WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND kind = ", ContainerKind::Diary.as_str());
    let diaries: i64 = scope.first(sql).await?.unwrap_or(0);
    if diaries.saturating_add(i64::from(coming)) > i64::from(DIARIES_PER_SPACE) {
        return Err(ContainerError::TooManyDiaries {
            limit: DIARIES_PER_SPACE,
        }
        .into());
    }
    Ok(())
}

/// Holds the workspace of a diary that is in the trash, before the row of the trash is
/// held to bring it back: a workspace is held before the trash, and [`check_place`]
/// holds this one. Nothing is held for what is no diary, or is not in the trash.
pub(crate) async fn hold_place_of_deleted(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT container FROM deleted_containers WHERE id = ");
    sql.bind(Id(container_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let container: Container = from_json(&row, 0, "container")?;
    if container.kind == ContainerKind::Diary {
        workspace_membership::hold_workspace(scope, &container.workspace_id).await?;
    }
    Ok(())
}
