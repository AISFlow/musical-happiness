//! What an account leaves of an organization: its places in the workspaces, who takes over
//! what it alone held, and the organization itself, put out of use where nobody is left.

use fvoci_model::{
    AuditAction, ContainerMember, ContainerRole, OrgRole, OrganizationName, WorkspaceRole,
};

use super::{Erasing, HandedOver, UNLIKE_ANY, personal};
use crate::account_erasure::initiator::ErasureInitiator;
use crate::audit::{self, AuditActor, AuditEntry};
use crate::containers::{delete_member, find_member, save_member};
use crate::db::{
    DeletedContainersHeld, Id, LockRank, OptId, OrganizationHeld, Param, RowLock, Scope, Time,
};
use crate::error::StoreError;
use crate::sessions::{self, SessionsEnded};
use crate::trash::{self, Purged, TrashedRoles};
use crate::{email_revert, members, password_reset, workspace_membership};

/// What went with an organization that went with the account of its only person: its
/// boards, blocks and files, and the sessions made through its provider.
#[must_use = "close the connections of the sessions it ended with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub struct RemovedOrganization {
    /// Its boards and blocks, and their files.
    pub purged: Purged,
    /// The sessions made through its provider, which went with it.
    pub ended: SessionsEnded,
}

/// What an account's leaving an organization came to: as it is erased, or of its own
/// accord ([`crate::Store::leave_organization`]), which removes nothing and keeps nothing for a
/// newcomer.
#[derive(Debug, PartialEq, Eq, Default)]
pub struct LeftFrom {
    /// The workspaces the account left, in use or in the trash.
    pub left: Vec<String>,
    /// The boards that passed to somebody else, for the account was their only admin.
    pub handed_over: Vec<HandedOver>,
    /// What went with the organization, if it went: `None` for one that stays.
    pub removed: Option<RemovedOrganization>,
    /// Whether the organization was to go and stays, in use again, because somebody
    /// came into it after it was put out of use: it has no administrator then, and
    /// neither the provider's settings nor the links it had (they went when it was put
    /// out of use), which the server's operator is to be told.
    pub kept_for_newcomer: bool,
    /// Whether the removed organization was the account's own personal space.
    pub removed_own_space: bool,
    /// The workspaces in use the account was the only administrator of: an
    /// administrator of the organization is to step in.
    pub workspaces_without_administrator: Vec<String>,
    /// The boards the account was the only admin of that passed to nobody.
    pub boards_without_admin: Vec<String>,
    /// Zeroed content-addressed blob paths freed by deleting the member's personal drive.
    pub zeroed_blob_paths: Vec<String>,
}

/// Marks the account as being erased from `now`, puts it out of use if it was in use,
/// and ends its sessions and credentials. Returns the sessions it ended, or `None`
/// where it marked nothing: an account that is no more to be erased, its asking taken
/// back since it was read, which the statement waits for and sees.
pub(super) async fn mark(
    scope: &mut Scope<'_>,
    user_id: &str,
    now: i64,
    erasing: Erasing,
    initiator: &ErasureInitiator,
) -> Result<Option<SessionsEnded>, StoreError> {
    let mut sql = scope.sql("UPDATE users SET erase_started_at = ");
    sql.bind(Time(now))
        .push_bind(", erase_kind = ", initiator.kind.as_str())
        .push_bind(", erase_actor_channel = ", initiator.actor_channel.as_str())
        .push_bind(
            ", erase_actor_user_id = ",
            OptId(initiator.actor_user_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", deleted_at = COALESCE(deleted_at, ", Time(now))
        .push_bind("), updated_at = ", Time(now))
        .push_bind(
            " WHERE erase_started_at IS NULL AND erased_at IS NULL AND id = ",
            Id(user_id),
        );
    if erasing == Erasing::AfterTheWait {
        sql.push_bind(" AND delete_after <= ", Time(now));
    }
    if scope.execute(sql).await? == 0 {
        return Ok(None);
    }
    let ended = sessions::end_sign_ins_of_user(scope, user_id, sessions::KeptSession::None).await?;
    password_reset::end_links_of_user(scope, user_id).await?;
    email_revert::end_of_user(scope, user_id).await?;
    Ok(Some(ended))
}

/// Waits for whoever is on their way into the `organizations`, on PostgreSQL: a sign-in
/// through a provider holds the provider's settings, and an acceptance its link, until
/// it ends. Held here in turn, after the organizations' rows (`link_locks`), they are in
/// an organization, or refused, before it is asked who is in it; whoever comes after
/// waits for this transaction, and finds the provider gone and the link revoked. The
/// providers of every organization are held before the links of any, in the order of
/// the organizations, as their ranks have them.
pub(super) async fn wait_for_who_comes_in(
    scope: &mut Scope<'_>,
    organizations: &[OrganizationName],
) -> Result<(), StoreError> {
    for (rank, select) in [
        (
            LockRank::Provider,
            "SELECT id FROM oidc_providers WHERE org_id = ",
        ),
        (
            LockRank::Invitation,
            "SELECT id FROM invitations WHERE org_id = ",
        ),
    ] {
        for organization in organizations {
            let mut sql = scope.sql(select);
            sql.bind(Id(&organization.id)).push(" ORDER BY id");
            scope
                .hold(rank, &organization.id, sql, RowLock::Update)
                .await?;
        }
    }
    Ok(())
}

/// Puts an organization out of use at `now`, closing its provider, domains, and links.
pub(super) async fn put_out_of_use(
    scope: &mut Scope<'_>,
    org_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE organizations SET deleted_at = ");
    sql.bind(Time(now))
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE deleted_at IS NULL AND id = ", Id(org_id));
    scope.execute(sql).await?;
    let mut sql = scope.sql("DELETE FROM oidc_providers WHERE org_id = ");
    sql.bind(Id(org_id));
    scope.execute(sql).await?;
    crate::oidc_domains::delete_for_org(scope, org_id).await?;
    let mut sql = scope.sql("UPDATE invitations SET revoked_at = ");
    sql.bind(Time(now))
        .push_bind(" WHERE revoked_at IS NULL AND org_id = ", Id(org_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Puts the scope's organization, which was put out of use to go, back in use.
pub(super) async fn put_back_in_use(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE organizations SET deleted_at = NULL WHERE id = ");
    sql.bind(scope.org()?);
    scope.execute(sql).await?;
    Ok(())
}

/// Whether the erasing of the account began and did not end.
pub(super) async fn is_being_erased(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM users WHERE erase_started_at IS NOT NULL AND erased_at IS NULL AND id = ",
    );
    sql.bind(Id(user_id));
    scope.exists(sql).await
}

/// Whether the scope's organization is the user's own space.
pub(super) async fn is_own_space_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organizations WHERE id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND owner_id = ", Id(user_id));
    scope.exists(sql).await
}

/// Whether the scope's organization is out of use to go with an account (no `purge_after`).
pub(super) async fn is_out_of_use(scope: &mut Scope<'_>) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organizations WHERE deleted_at IS NOT NULL AND id = ");
    sql.bind(scope.org()?).push(" AND purge_after IS NULL");
    scope.exists(sql).await
}

/// Whether the user is an administrator of the scope's organization: an organization
/// put out of use to go was put so for its administrator, and for nobody else who has
/// something left in it.
pub(super) async fn administers_organization(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organization_members WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push_bind(" AND role = ", OrgRole::Admin.as_str());
    scope.exists(sql).await
}

/// Takes the user out of each workspace of the scope's organization they are in, in use
/// or in the trash ([`leave_workspace`]), and writes down what came of it in `left`.
pub(crate) async fn leave_every_workspace(
    scope: &mut Scope<'_>,
    user_id: &str,
    actor: &AuditActor,
    left: &mut LeftFrom,
) -> Result<(), StoreError> {
    for workspace_id in workspaces_of(scope, user_id).await? {
        let Some(out) = leave_workspace(scope, &workspace_id, user_id, actor).await? else {
            continue;
        };
        left.handed_over.extend(out.handed_over);
        left.boards_without_admin.extend(out.without_admin);
        if out.without_administrator {
            left.workspaces_without_administrator
                .push(workspace_id.clone());
        }
        left.left.push(workspace_id);
    }
    Ok(())
}

/// The workspaces of the scope's organization the user is in, in use or in the trash,
/// by identifier.
async fn workspaces_of(scope: &mut Scope<'_>, user_id: &str) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT wm.workspace_id FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id WHERE wm.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" AND w.org_id = ", scope.org()?)
        .push(" ORDER BY wm.workspace_id");
    scope.all(sql).await
}

/// Takes the user out of a workspace of the scope's organization, in use or in the
/// trash, as `workspace_membership` takes a member out, but for two things: the last
/// administrator goes too (an administrator of the organization steps in), and a board
/// left without an admin passes to another administrator of the workspace, not to who
/// asks. The locks are taken in the same order. `None` for a workspace that is not
/// there.
async fn leave_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    actor: &AuditActor,
) -> Result<Option<LeftWorkspace>, StoreError> {
    let mut sql = scope.sql("SELECT deleted_at FROM workspaces WHERE id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?);
    sql.push_lock(scope.row_lock(LockRank::Workspace, workspace_id, RowLock::NoKeyUpdate));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let in_use = row.opt_time(0)?.is_none();
    let containers = workspace_membership::hold_containers_of(scope, workspace_id, user_id).await?;
    let held_trashed = trash::hold_deleted_containers(scope, workspace_id).await?;
    let role = workspace_membership::held_role(scope, workspace_id, user_id).await?;
    let mut left = LeftWorkspace {
        without_administrator: in_use
            && role == Some(WorkspaceRole::Admin)
            && workspace_membership::is_only_administrator(scope, workspace_id, user_id).await?,
        ..LeftWorkspace::default()
    };
    let heir = heir_in(scope, workspace_id, user_id).await?;
    for container_id in &containers {
        let administers = find_member(scope, container_id, user_id)
            .await?
            .is_some_and(|member| member.role == ContainerRole::Admin);
        let alone = administers && members::is_only_admin(scope, container_id, user_id).await?;
        if alone && heir.is_none() {
            left.without_admin.push(container_id.clone());
        }
        if alone && let Some(heir_id) = &heir {
            let admin = ContainerMember::new(container_id, heir_id, ContainerRole::Admin);
            save_member(scope, &admin).await?;
            let entry = AuditEntry::by(
                actor,
                workspace_id,
                AuditAction::AddedToContainer,
                container_id,
            )
            .with_subject(heir_id);
            audit::record_entry(scope, &entry).await?;
            left.handed_over.push(HandedOver {
                workspace_id: workspace_id.to_owned(),
                container_id: container_id.clone(),
                heir_id: heir_id.clone(),
            });
        }
        delete_member(scope, container_id, user_id).await?;
    }
    trash::change_member_of_deleted_containers(scope, workspace_id, user_id, TrashedRoles::Forget)
        .await?;
    forget_places_in_the_trash(scope, held_trashed, workspace_id, user_id).await?;
    crate::unit_progress::forget_user_in_workspace(scope, workspace_id, user_id).await?;
    crate::course_exams::forget_user_in_workspace(scope, workspace_id, user_id).await?;
    crate::unit_reviews::forget_user_in_workspace(scope, workspace_id, user_id).await?;
    crate::container_team_membership::remove_workspace_teams(scope, workspace_id, user_id).await?;
    crate::api_tokens::forget_workspace_of_user(scope, workspace_id, user_id).await?;
    let mut sql = scope.sql("DELETE FROM workspace_members WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    scope.execute(sql).await?;
    Ok(Some(left))
}

/// What an account's leaving a workspace came to.
#[derive(Debug, Default)]
struct LeftWorkspace {
    /// The boards that passed to the heir.
    handed_over: Vec<HandedOver>,
    /// The boards the account alone was the admin of, when there is no heir.
    without_admin: Vec<String>,
    /// Whether the workspace is in use and the account alone administered it.
    without_administrator: bool,
}

/// Takes the places the user filed the boards of a workspace under out of what its
/// boards in the trash would come back with (`deleted_containers.places`): the places
/// are theirs alone, and go with them. The caller holds the boards in the trash.
async fn forget_places_in_the_trash<'c>(
    scope: &mut Scope<'c>,
    _held: DeletedContainersHeld<'c>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id, places FROM deleted_containers WHERE workspace_id = ");
    sql.bind(Id(workspace_id));
    for row in scope.fetch_all(sql).await? {
        let places: Vec<serde_json::Value> = trash::from_json(&row, 1, "places")?;
        let theirs = |place: &serde_json::Value| place["userId"] == user_id;
        if !places.iter().any(theirs) {
            continue;
        }
        let kept: Vec<serde_json::Value> =
            places.into_iter().filter(|place| !theirs(place)).collect();
        let mut sql = scope.sql("UPDATE deleted_containers SET places = ");
        sql.bind(Param::jsonb(&kept)?)
            .push_bind(" WHERE id = ", Id(&row.id(0)?));
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Who a board of the workspace passes to when the user goes: the administrator of the
/// workspace, other than the user, who has been one longest among those whose account
/// is in use and who are in the workspace on their own account. One who joined as the
/// organization's administrator is none: what they got while joined ends with the
/// joining.
async fn heir_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT wm.user_id FROM workspace_members AS wm JOIN users AS u ON u.id = wm.user_id \
         WHERE u.deleted_at IS NULL AND u.erased_at IS NULL \
         AND u.processing_suspended_at IS NULL AND wm.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND wm.user_id <> ", Id(user_id))
        .push_bind(" AND wm.role = ", WorkspaceRole::Admin.as_str())
        .push_bind(" AND wm.via_org_admin = ", false)
        .push(" ORDER BY wm.created_at, wm.user_id LIMIT 1");
    scope.first(sql).await
}

/// Removes the user's remaining org-scoped rows, membership, unused invitations, and
/// personal WebDAV drive, returning any blob paths whose `ref_count` reached `0`.
pub(crate) async fn leave_organization<'c>(
    scope: &mut Scope<'c>,
    _held: OrganizationHeld<'c>,
    user_id: &str,
    actor_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("DELETE FROM container_members WHERE user_id = ");
    sql.bind(Id(user_id))
        .push(
            " AND container_id IN (SELECT c.id FROM containers AS c \
             JOIN workspaces AS w ON w.id = c.workspace_id WHERE w.org_id = ",
        )
        .bind(scope.org()?)
        .push(")");
    scope.execute(sql).await?;
    // Also what they followed without a role: a page of a wiki open to its workspace.
    let mut sql = scope.sql("DELETE FROM subscriptions WHERE user_id = ");
    sql.bind(Id(user_id))
        .push(
            " AND block_id IN (SELECT b.id FROM blocks AS b \
             JOIN containers AS c ON c.id = b.container_id \
             JOIN workspaces AS w ON w.id = c.workspace_id WHERE w.org_id = ",
        )
        .bind(scope.org()?)
        .push(")");
    scope.execute(sql).await?;
    trash::forget_watcher_of_organization(scope, user_id).await?;
    crate::unit_progress::forget_user_in_organization(scope, user_id).await?;
    crate::course_exams::forget_user_in_organization(scope, user_id).await?;
    // Serialize with concurrent `start_time_entry` / `create_time_entry` / personal review
    // and note writes (which hold `users`) so an in-flight write cannot insert an orphan
    // after we clear rows.
    crate::users::hold_user_for_cleanup(scope, user_id).await?;
    crate::reactions::forget_user_in_organization(scope, user_id).await?;
    crate::unit_reviews::forget_user_in_organization(scope, user_id).await?;
    // Their stars on every workspace of it, as soon as they leave it: not only once
    // the account is erased for good (`PERSONAL_DELETES`).
    crate::favorites::forget_user_in_organization(scope, user_id).await?;
    personal::forget_org_personal_rows(scope, user_id).await?;
    crate::api_tokens::forget_organization_of_user(scope, user_id).await?;
    let mut sql = scope.sql("DELETE FROM organization_members WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(" AND org_id = ", scope.org()?);
    if scope.execute(sql).await? > 0 {
        crate::webhook_outbox::note_member(scope, user_id, None, actor_id).await?;
    }
    // Twice: the links made like another for the recipients of its mail first, and then
    // the link they were made like, once none is left of them.
    for _ in 0..2 {
        let mut sql = scope.sql("DELETE FROM invitations WHERE uses = 0 AND created_by = ");
        sql.bind(Id(user_id))
            .push_bind(" AND org_id = ", scope.org()?)
            .push(UNLIKE_ANY);
        scope.execute(sql).await?;
    }
    // Last, past every other rank: their WebDAV tokens, locks, library and personal drive.
    crate::dav::tree::forget_member_in_tx(scope, user_id).await
}

/// Whether the account still has a place in an organization, whichever.
pub(super) async fn has_a_place(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    for select in [
        "SELECT 1 FROM organization_members WHERE user_id = ",
        "SELECT 1 FROM workspace_members WHERE user_id = ",
        "SELECT 1 FROM container_members WHERE user_id = ",
    ] {
        let mut sql = scope.sql(select);
        sql.bind(Id(user_id)).push(" LIMIT 1");
        if scope.exists(sql).await? {
            return Ok(true);
        }
    }
    Ok(false)
}
