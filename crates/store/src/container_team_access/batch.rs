//! Batched container access fact reads for multiple containers in one connection checkout.

use std::collections::{HashMap, HashSet};

use fvoci_model::{Block, ContainerMember, ContainerRole, is_id};

use super::{ContainerAccessFacts, role_from_rank};
use crate::db::{Id, Ids, Scope};
use crate::directory::WorkspaceAccess;
use crate::{StoreError, containers};

/// Maximum containers bound per batched `ANY(...)` statement.
const BATCH_MAX: usize = 500;

/// One snapshot-consistent chunk of external reference blocks, the caller's current
/// workspace membership, and access facts for every container referenced in the chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct RefResolutionChunk {
    /// Current workspace membership and session-opening rule for the caller in the source
    /// workspace at this snapshot; `None` if removed or if the workspace/org was deleted.
    pub workspace_access: Option<WorkspaceAccess>,
    /// Named blocks (without bodies) found in the source organization for this chunk.
    pub blocks: Vec<Block>,
    /// Container access facts for each unique container referenced by `blocks`.
    pub containers: HashMap<String, ContainerAccessFacts>,
}

/// Reads `named_blocks`, the caller's current `WorkspaceAccess` in `workspace_id`, and
/// `access_facts_many` for all unique containers of those blocks inside one shared `scope`.
pub(super) async fn named_blocks_with_access_facts_in(
    scope: &mut Scope<'_>,
    block_ids: &[&str],
    workspace_id: &str,
    user_id: &str,
) -> Result<RefResolutionChunk, StoreError> {
    let blocks = crate::linked_blocks::named_blocks_in(scope, block_ids).await?;
    if blocks.is_empty() || !is_id(user_id) {
        return Ok(RefResolutionChunk {
            workspace_access: None,
            blocks: Vec::new(),
            containers: HashMap::new(),
        });
    }
    let workspace_access =
        crate::directory::workspace_access_in(scope, user_id, workspace_id).await?;
    if workspace_access.is_none() {
        return Ok(RefResolutionChunk {
            workspace_access: None,
            blocks: Vec::new(),
            containers: HashMap::new(),
        });
    }
    let container_ids: Vec<&str> = blocks.iter().map(|b| b.container_id.as_str()).collect();
    let containers = access_facts_many(scope, &container_ids, user_id).await?;
    Ok(RefResolutionChunk {
        workspace_access,
        blocks,
        containers,
    })
}

/// Reads containers, direct memberships, and highest active inherited team roles for
/// `container_ids` and `user_id` on one shared connection scope.
///
/// Only containers visible in `scope`'s organization are returned in the map; missing or
/// unreachable containers are absent, matching [`super::access_facts`].
pub(super) async fn access_facts_many(
    scope: &mut Scope<'_>,
    container_ids: &[&str],
    user_id: &str,
) -> Result<HashMap<String, ContainerAccessFacts>, StoreError> {
    let mut seen = HashSet::with_capacity(container_ids.len());
    let unique: Vec<&str> = container_ids
        .iter()
        .copied()
        .filter(|id| is_id(id) && seen.insert(*id))
        .collect();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let mut out = HashMap::with_capacity(unique.len());
    for chunk in unique.chunks(BATCH_MAX) {
        let mut sql = scope.sql([
            "SELECT ",
            containers::CONTAINER_SELECT_B,
            " FROM containers AS b WHERE b.id = ANY(",
        ]);
        sql.bind(Ids(chunk)).push(")");
        let mut found_ids = Vec::new();
        for row in scope.fetch_all(sql).await? {
            let container = containers::container_from_row_at(&row, 0)?;
            found_ids.push(container.id.clone());
            out.insert(
                container.id.clone(),
                ContainerAccessFacts {
                    container: Some(container),
                    member: None,
                    team_role: None,
                },
            );
        }
        if found_ids.is_empty() || !is_id(user_id) {
            continue;
        }
        let found_refs: Vec<&str> = found_ids.iter().map(String::as_str).collect();
        attach_direct_members(scope, &found_refs, user_id, &mut out).await?;
        attach_team_roles(scope, &found_refs, user_id, &mut out).await?;
    }
    Ok(out)
}

async fn attach_direct_members(
    scope: &mut Scope<'_>,
    container_ids: &[&str],
    user_id: &str,
    out: &mut HashMap<String, ContainerAccessFacts>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT container_id, role FROM container_members WHERE ");
    sql.push_bind("container_id = ANY(", Ids(container_ids))
        .push_bind(") AND user_id = ", Id(user_id));
    for row in scope.fetch_all(sql).await? {
        let container_id = row.id(0)?;
        let raw_role = row.text(1)?;
        let role = raw_role.parse().map_err(|_| StoreError::Corrupt {
            column: "role",
            reason: format!("unknown member role {raw_role:?}"),
        })?;
        if let Some(entry) = out.get_mut(&container_id) {
            entry.member = Some(ContainerMember {
                container_id,
                user_id: user_id.to_owned(),
                role,
                synthetic: false,
                inherited_role: None,
            });
        }
    }
    Ok(())
}

async fn attach_team_roles(
    scope: &mut Scope<'_>,
    container_ids: &[&str],
    user_id: &str,
    out: &mut HashMap<String, ContainerAccessFacts>,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT bt.container_id, CAST(MAX(CASE bt.role \
           WHEN 'editor' THEN 3 \
           WHEN 'commenter' THEN 2 \
           WHEN 'viewer' THEN 1 \
           ELSE 99 END) AS BIGINT) \
         FROM container_teams bt JOIN ",
    );
    sql.push(&crate::teams::present_members(scope))
        .push(
            " tm ON tm.team_id = bt.team_id \
             AND tm.workspace_id = bt.workspace_id \
             AND tm.org_id = bt.org_id \
             WHERE bt.org_id = ",
        )
        .bind(org)
        .push_bind(" AND bt.container_id = ANY(", Ids(container_ids))
        .push_bind(") AND tm.user_id = ", Id(user_id))
        .push(" GROUP BY bt.container_id");
    for row in scope.fetch_all(sql).await? {
        let container_id = row.id(0)?;
        let team_role = ContainerRole::from(role_from_rank(row.int(1)?)?);
        if let Some(entry) = out.get_mut(&container_id) {
            entry.team_role = Some(team_role);
        }
    }
    Ok(())
}
