//! Who may run a rule: what its owner is where it runs, asked of the server's gate each
//! time it fires, and whom it may give a card to.

use fvoci_model::{Container, ContainerRole, OrgRole, WorkspaceRole};

use crate::container_team_access;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// Whether the owner of a rule may still run it, as the server says from what they are
/// where it runs: one who may manage the board's automations (share the board) and its
/// cards. The store asks it each time a rule fires.
pub type AutomationGate = fn(&OwnerStanding) -> bool;

/// What the owner of a rule is where it runs, read when it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerStanding {
    /// The board, as it is stored.
    pub board: Container,
    /// The owner's role on the board, as stored; `None` for no member.
    pub board_role: Option<ContainerRole>,
    /// The highest role a team of theirs has on the board.
    pub team_role: Option<ContainerRole>,
    /// What they are in the board's workspace; `None` for no member of it, or an
    /// account that is gone.
    pub workspace_role: Option<WorkspaceRole>,
    /// What they are in its organization.
    pub org_role: Option<OrgRole>,
}

/// What `owner_id` is where the rules of `board` run; `None` for nobody, and for a
/// board that is not there for them.
pub(crate) async fn standing(
    scope: &mut Scope<'_>,
    owner_id: &str,
    board: &Container,
) -> Result<Option<OwnerStanding>, StoreError> {
    if owner_id.is_empty() {
        return Ok(None);
    }
    let facts = container_team_access::access_facts(scope, &board.id, owner_id).await?;
    let Some(container) = facts.container else {
        return Ok(None);
    };
    let mut sql = scope.sql(
        "SELECT wm.role, om.role FROM workspace_members AS wm \
         JOIN users AS u ON u.id = wm.user_id \
         LEFT JOIN organization_members AS om \
         ON om.org_id = wm.org_id AND om.user_id = wm.user_id WHERE wm.workspace_id = ",
    );
    sql.bind(Id(&container.workspace_id))
        .push_bind(" AND wm.user_id = ", Id(owner_id))
        .push(" AND u.deleted_at IS NULL AND u.erased_at IS NULL");
    let (workspace_role, org_role) = match scope.fetch_optional(sql).await? {
        None => (None, None),
        Some(row) => (
            Some(role::<WorkspaceRole>(&row.text(0)?)?),
            row.opt_text(1)?
                .map(|word| role::<OrgRole>(&word))
                .transpose()?,
        ),
    };
    Ok(Some(OwnerStanding {
        board: container,
        board_role: facts.member.map(|member| member.role),
        team_role: facts.team_role,
        workspace_role,
        org_role,
    }))
}

fn role<R: std::str::FromStr>(word: &str) -> Result<R, StoreError> {
    word.parse().map_err(|_| StoreError::Corrupt {
        column: "role",
        reason: format!("`{word}` is no role"),
    })
}

/// Whether every user of `users` is a person of the workspace whose account is not
/// gone: whom a rule may give a card to.
pub(super) async fn all_people_of(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    users: &[&str],
) -> Result<bool, StoreError> {
    if users.is_empty() {
        return Ok(true);
    }
    let mut sql = scope.sql(
        "SELECT count(*) FROM workspace_members AS wm JOIN users AS u ON u.id = wm.user_id \
         WHERE wm.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push(" AND u.deleted_at IS NULL AND u.erased_at IS NULL AND wm.user_id IN (")
        .bind_list(users.iter().map(|user| Id(user)))
        .push(")");
    let found: i64 = scope.first(sql).await?.unwrap_or_default();
    Ok(usize::try_from(found).is_ok_and(|found| found == users.len()))
}
