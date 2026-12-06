//! Who may run a rule and whom its notices reach: what its owner, and each person it
//! tells, is where it runs, asked of the server's gate each time it fires; and whom it
//! may give a card to.

use fvoci_model::{Container, ContainerRole, OrgRole, WorkspaceRole};

use crate::container_team_access;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// What the server says of a person where a rule runs, from what they are there
/// ([`AutomationStanding`]): the store asks it each time a rule fires.
#[derive(Debug, Clone, Copy)]
pub struct AutomationGate {
    /// Whether the owner of a rule may still run it: one who may manage the board's
    /// automations (share the board) and its cards.
    pub may_run: fn(&AutomationStanding) -> bool,
    /// Whether one a rule tells reads the cards of the board, as the server asks before
    /// it tells them: whom a rule's notice reaches.
    pub reads: fn(&AutomationStanding) -> bool,
}

/// What a person is where a rule runs (its owner, or one it tells), read when it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationStanding {
    /// The board, as it is stored.
    pub board: Container,
    /// Their role on the board, as stored; `None` for no member.
    pub board_role: Option<ContainerRole>,
    /// The highest role a team of theirs has on the board.
    pub team_role: Option<ContainerRole>,
    /// What they are in the board's workspace; `None` for no member of it, or an
    /// account that is gone.
    pub workspace_role: Option<WorkspaceRole>,
    /// What they are in its organization.
    pub org_role: Option<OrgRole>,
}

/// What `user_id` is where the rules of `board` run; `None` for nobody, an account that
/// is gone or processing-suspended, no member of its workspace, and for a board that is
/// not there for them.
pub(crate) async fn standing(
    scope: &mut Scope<'_>,
    user_id: &str,
    board: &Container,
) -> Result<Option<AutomationStanding>, StoreError> {
    if user_id.is_empty() {
        return Ok(None);
    }
    let facts = container_team_access::access_facts(scope, &board.id, user_id).await?;
    let Some(container) = facts.container else {
        return Ok(None);
    };
    let mut sql = scope.sql(
        "SELECT wm.role, om.role FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN users AS u ON u.id = wm.user_id \
         LEFT JOIN organization_members AS om \
         ON om.org_id = wm.org_id AND om.user_id = wm.user_id WHERE wm.workspace_id = ",
    );
    sql.bind(Id(&container.workspace_id))
        .push(&scope.same_organization(&[("wm", "w")]))
        .push_bind(" AND wm.user_id = ", Id(user_id))
        .push(
            " AND w.deleted_at IS NULL AND o.deleted_at IS NULL \
             AND u.deleted_at IS NULL AND u.erased_at IS NULL \
             AND u.processing_suspended_at IS NULL",
        );
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let workspace_role = Some(role::<WorkspaceRole>(&row.text(0)?)?);
    let org_role = row
        .opt_text(1)?
        .map(|word| role::<OrgRole>(&word))
        .transpose()?;
    Ok(Some(AutomationStanding {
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

/// Those of `users` who switched off what the rules of boards tell them
/// (`notify_automations`): whom a rule tells nothing.
pub(super) async fn muting(
    scope: &mut Scope<'_>,
    users: &[String],
) -> Result<Vec<String>, StoreError> {
    if users.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = scope.sql(
        "SELECT user_id::text FROM user_settings WHERE NOT notify_automations AND user_id IN (",
    );
    sql.bind_list(users.iter().map(|user| Id(user))).push(")");
    scope.all(sql).await
}

/// Whether every user of `users` is a person of the workspace whose account is not
/// gone or processing-suspended: whom a rule may give a card to.
pub(super) async fn all_people_of(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    users: &[&str],
) -> Result<bool, StoreError> {
    if users.is_empty() {
        return Ok(true);
    }
    let mut sql = scope.sql(
        "SELECT count(*) FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN users AS u ON u.id = wm.user_id \
         WHERE wm.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push(&scope.same_organization(&[("wm", "w")]))
        .push(
            " AND w.deleted_at IS NULL AND o.deleted_at IS NULL \
             AND u.deleted_at IS NULL AND u.erased_at IS NULL \
             AND u.processing_suspended_at IS NULL AND wm.user_id IN (",
        )
        .bind_list(users.iter().map(|user| Id(user)))
        .push(")");
    let found: i64 = scope.first(sql).await?.unwrap_or_default();
    Ok(usize::try_from(found).is_ok_and(|found| found == users.len()))
}
