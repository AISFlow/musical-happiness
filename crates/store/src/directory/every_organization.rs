//! What asks across all organizations: single-organization transactions open the wall
//! for one read and close it again before anything else runs ([`open_wall`],
//! [`close_wall`], [`is_the_instances_organization`], [`organizations_made_by`],
//! [`of_people`]), while [`organizations_of_user`] reads directly under a
//! `Tenant::System` scope. Nothing is written past the wall.
//!
//! The opening and the closing are here too ([`open_wall`], [`close_wall`]), for the
//! one other place that opens a transaction's wall: a registration's statement on the
//! one link it was made by (`signups.rs`).

use std::collections::BTreeSet;

use fvoci_model::{OrgKind, OrgRole, UserOrganization, Workspace, new_id};

use crate::db::{Id, LockRank, Row, RowLock, Scope, Sql};
use crate::error::StoreError;
use crate::workspaces;

/// What the reach of a transaction was before its wall was opened.
#[must_use = "the wall is closed again with `close_wall`"]
pub(crate) struct OpenedWall {
    was_open: bool,
}

/// Opens the wall of the transaction of `scope`, on PostgreSQL: the rows of every
/// organization are in its reach until [`close_wall`] puts the reach back as it was,
/// which is not always closed: a transaction that opened it before keeps it open.
/// Only inside a transaction, whose setting the reach is.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the reach cannot be changed.
pub(crate) async fn open_wall(scope: &mut Scope<'_>) -> Result<OpenedWall, StoreError> {
    if scope.is_wall_open() {
        return Ok(OpenedWall { was_open: true });
    }
    set_reach(scope, "on").await?;
    scope.open_wall();
    Ok(OpenedWall { was_open: false })
}

/// Puts the reach of the transaction back as it was before [`open_wall`].
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the reach cannot be changed.
pub(crate) async fn close_wall(scope: &mut Scope<'_>, wall: OpenedWall) -> Result<(), StoreError> {
    if wall.was_open {
        return Ok(());
    }
    set_reach(scope, "off").await?;
    scope.close_wall();
    Ok(())
}

async fn set_reach(scope: &mut Scope<'_>, reach: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT set_config('fvoci.system', ");
    sql.bind(reach).push(", true)");
    scope.fetch_optional(sql).await?;
    Ok(())
}

/// Runs the one read `read` with the rows of every organization in reach, in the
/// transaction of `scope`, which is one of an organization, and puts the reach back
/// as it was. Only inside a transaction, whose setting the reach is.
///
/// # Errors
///
/// Returns [`StoreError::NoOrganization`] for a scope that names no organization: what such a scope reaches is not this function's to change, and
/// a read that it could not make would answer as if there were nothing to find.
/// Returns the error of `read`, and [`StoreError::Database`] if the reach cannot be
/// changed. It is put back whatever `read` answered; where that fails after `read`
/// failed, the error of `read` is the one returned, and the transaction is one
/// PostgreSQL takes nothing more in.
async fn past_the_wall<T>(
    scope: &mut Scope<'_>,
    read: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    if !scope.has_org() {
        return Err(StoreError::NoOrganization);
    }
    let wall = open_wall(scope).await?;
    let result = read(scope).await;
    let closed = close_wall(scope, wall).await;
    match (result, closed) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
    }
}

/// Whether the organization of `scope` is the instance's own: the oldest one in use,
/// whose administrators are the instance's (`members::follow_instance_role`). Asked in
/// the caller's transaction, so that the answer holds for what it does; the
/// organization's wall hides the others, and is opened for this one read.
pub(crate) async fn is_the_instances_organization(
    scope: &mut Scope<'_>,
) -> Result<bool, StoreError> {
    let Some(org) = scope.org_id() else {
        return Ok(false);
    };
    let oldest = past_the_wall(scope, async |scope| oldest_organization(scope).await).await?;
    Ok(oldest.is_some_and(|id| id == org))
}

/// How many organizations in use the account `user_id` made, that people work in
/// together: by signing up with the name of one, or later. Of all, which the wall of
/// the caller's transaction hides and is opened for this one read. Not the ones it was
/// let into, and not its own space.
///
/// # Errors
///
/// Returns [`StoreError::NoOrganization`] for a scope that names no organization: the
/// count is asked by a transaction that makes one, and nothing is counted as none
/// for want of reach.
pub(crate) async fn organizations_made_by(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<i64, StoreError> {
    past_the_wall(scope, async |scope| {
        let mut sql = scope.sql("SELECT COUNT(*) FROM organizations WHERE created_by = ");
        sql.bind(Id(user_id))
            .push(" AND deleted_at IS NULL AND is_system = false")
            .push_bind(" AND kind = ", OrgKind::Shared.as_str());
        Ok(scope.first(sql).await?.unwrap_or(0))
    })
    .await
}

/// Every organization in use that people work in together of which `user_id` is a
/// member, oldest first: includes organizations where the account is in no workspace,
/// and leaves out personal spaces and organizations where it is only a workspace guest.
/// Called in a scope that reaches every organization.
pub(super) async fn organizations_of_user(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Vec<UserOrganization>, StoreError> {
    let mut sql = scope.sql(
        "SELECT o.id, o.name, om.role FROM organization_members AS om \
         JOIN organizations AS o ON o.id = om.org_id WHERE om.user_id = ",
    );
    sql.bind(Id(user_id))
        .push(" AND o.deleted_at IS NULL AND o.is_system = false")
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push(" ORDER BY o.created_at, o.id");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(UserOrganization {
                id: row.id(0)?,
                name: row.text(1)?,
                role: role(row, 2)?,
            })
        })
        .collect()
}

/// Appends the condition that `kind`, the column of an organization's kind, says one
/// that people work in together. Written into the statement and not bound: the index
/// of those organizations by age (`organizations_of_people_idx`) holds no account's own
/// space, and a database reads it only for a statement that says the kind itself. For the reads that look
/// for the oldest of them among however many spaces the accounts have.
pub(crate) fn of_people(sql: &mut Sql, kind: &'static str) {
    sql.push(" AND ")
        .push(kind)
        .push(" = '")
        .push(OrgKind::Shared.as_str())
        .push("'");
}

pub(super) async fn create_organization(
    scope: &mut Scope<'_>,
    name: &str,
    workspace: &Workspace,
) -> Result<String, StoreError> {
    let id = new_id();
    workspaces::insert_organization(scope, Id(&id), name, workspace).await?;
    Ok(id)
}

/// Reads a role from a column.
pub(super) fn role<R: std::str::FromStr<Err = fvoci_model::UnknownRole>>(
    row: &Row,
    index: usize,
) -> Result<R, StoreError> {
    row.text(index)?
        .parse()
        .map_err(|error: fvoci_model::UnknownRole| StoreError::Corrupt {
            column: "role",
            reason: error.to_string(),
        })
}

/// Reads the kind of an organization from a column.
pub(crate) fn org_kind(row: &Row, index: usize) -> Result<OrgKind, StoreError> {
    row.text(index)?
        .parse()
        .map_err(|error: fvoci_model::UnknownOrgKind| StoreError::Corrupt {
            column: "kind",
            reason: error.to_string(),
        })
}

/// The instance's own organization as `scope` reaches the organizations: the oldest
/// non-system one in use that people work in together.
pub(crate) async fn oldest_organization(
    scope: &mut Scope<'_>,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT id FROM organizations WHERE is_system = ");
    sql.bind(false).push(" AND deleted_at IS NULL");
    of_people(&mut sql, "kind");
    sql.push(" ORDER BY created_at, id LIMIT 1");
    scope.first(sql).await
}

/// The organization that is the space of the account `user_id`, in use or not, by
/// who owns it: in a scope that reaches every organization.
pub(crate) async fn space_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT id FROM organizations WHERE owner_id = ");
    sql.bind(Id(user_id));
    scope.first(sql).await
}

/// Runs `read` with `fvoci.system = 'on'` inside any transaction (global or
/// organization-scoped) and restores the previous wall state afterward.
async fn across_organizations<T>(
    scope: &mut Scope<'_>,
    read: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let wall = open_wall(scope).await?;
    let result = read(scope).await;
    let closed = close_wall(scope, wall).await;
    match (result, closed) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
    }
}

/// How many organization or provider identifiers one `FOR SHARE` batch locks at once.
const OIDC_LOCK_BATCH: usize = 300;

/// Candidate OIDC providers whose rows and parent organizations are held under `FOR SHARE`
/// (`LockRank::Organization` -> `LockRank::Provider`) before locking the account row,
/// preventing write-skew with concurrent provider disable/delete or organization deletion.
pub(crate) struct HeldOidcProviders {
    provider_ids: Vec<String>,
}

/// Appends the joins and admission predicate for an OIDC provider that would actually
/// admit `user_id` during sign-in (enabled, active shared organization, and either
/// `auto_join` or active organization/workspace membership).
fn push_admitting_oidc_query(sql: &mut Sql, user_id: &str) {
    sql.push(
        " FROM user_identities AS i \
         JOIN oidc_providers AS p ON p.issuer = i.issuer AND p.enabled \
         JOIN organizations AS o ON o.id = p.org_id AND o.deleted_at IS NULL \
         AND o.is_system = false",
    )
    .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
    .push_bind(" WHERE i.user_id = ", Id(user_id))
    .push(
        " AND (p.auto_join \
         OR EXISTS (SELECT 1 FROM organization_members AS om \
         WHERE om.org_id = o.id AND om.user_id = i.user_id) \
         OR EXISTS (SELECT 1 FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id \
         WHERE w.org_id = o.id AND wm.org_id = o.id \
         AND w.deleted_at IS NULL AND wm.user_id = i.user_id))",
    );
}

/// Holds candidate admitting organizations (`LockRank::Organization`) and OIDC providers
/// (`LockRank::Provider`) for `user_id` under `FOR SHARE` in ascending identifier order,
/// before the caller locks the account (`LockRank::Users`).
pub(crate) async fn hold_active_oidc_providers(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<HeldOidcProviders, StoreError> {
    across_organizations(scope, async |scope| {
        let mut sql = scope.sql("SELECT DISTINCT o.id, p.id");
        push_admitting_oidc_query(&mut sql, user_id);
        let rows = scope.fetch_all(sql).await?;
        if rows.is_empty() {
            return Ok(HeldOidcProviders {
                provider_ids: Vec::new(),
            });
        }
        let mut org_ids = BTreeSet::new();
        let mut provider_ids = BTreeSet::new();
        for row in &rows {
            org_ids.insert(row.id(0)?);
            provider_ids.insert(row.id(1)?);
        }
        let org_ids: Vec<String> = org_ids.into_iter().collect();
        for batch in org_ids.chunks(OIDC_LOCK_BATCH) {
            let mut lock = scope.sql("SELECT id FROM organizations WHERE id IN (");
            lock.bind_list(batch.iter().map(|id| Id(id)))
                .push(") ORDER BY id");
            let clause = scope.rows_lock(
                LockRank::Organization,
                batch.iter().map(String::as_str),
                RowLock::Share,
            );
            lock.push_lock(clause);
            scope.fetch_all(lock).await?;
        }
        let provider_ids: Vec<String> = provider_ids.into_iter().collect();
        for batch in provider_ids.chunks(OIDC_LOCK_BATCH) {
            let mut lock = scope.sql("SELECT id FROM oidc_providers WHERE id IN (");
            lock.bind_list(batch.iter().map(|id| Id(id)))
                .push(") ORDER BY id");
            let clause = scope.rows_lock(
                LockRank::Provider,
                batch.iter().map(String::as_str),
                RowLock::Share,
            );
            lock.push_lock(clause);
            scope.fetch_all(lock).await?;
        }
        Ok(HeldOidcProviders { provider_ids })
    })
    .await
}

/// Whether `user_id` still has an OIDC identity among `held` backed by an enabled,
/// admitting provider in an active shared organization, re-checked after holding both the
/// provider/organization locks and the account lock.
pub(crate) async fn has_active_oidc_identity(
    scope: &mut Scope<'_>,
    user_id: &str,
    held: &HeldOidcProviders,
) -> Result<bool, StoreError> {
    if held.provider_ids.is_empty() {
        return Ok(false);
    }
    across_organizations(scope, async |scope| {
        for batch in held.provider_ids.chunks(OIDC_LOCK_BATCH) {
            let mut sql = scope.sql("SELECT 1");
            push_admitting_oidc_query(&mut sql, user_id);
            sql.push(" AND p.id IN (")
                .bind_list(batch.iter().map(|id| Id(id)))
                .push(")");
            if scope.exists(sql).await? {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .await
}

/// Whether `user_id` administers any active or scheduled-for-deletion organization whose
/// `require_passkey` policy was already on before `passkey_created_at`: a password-minted
/// passkey created after that time must not launder itself into an immediate passkey.
pub(crate) async fn passkey_in_org_cooldown(
    scope: &mut Scope<'_>,
    user_id: &str,
    passkey_created_at: i64,
) -> Result<bool, StoreError> {
    across_organizations(scope, async |scope| {
        let mut sql = scope.sql(
            "SELECT 1 FROM organization_members AS om \
             JOIN organizations AS o ON o.id = om.org_id \
             WHERE om.user_id = ",
        );
        sql.bind(Id(user_id))
            .push(
                " AND om.role = 'admin' \
                  AND (o.deleted_at IS NULL OR o.purge_after IS NOT NULL) \
                  AND o.require_passkey \
                  AND (o.require_passkey_at IS NULL OR o.require_passkey_at < ",
            )
            .bind(crate::db::Time(passkey_created_at))
            .push(")");
        scope.exists(sql).await
    })
    .await
}

/// The role of `user_id` in shared active organization `org_id`, if any.
pub(crate) async fn org_role_of_user(
    scope: &mut Scope<'_>,
    user_id: &str,
    org_id: &str,
) -> Result<Option<OrgRole>, StoreError> {
    let mut sql = scope.sql(
        "SELECT om.role FROM organization_members AS om \
         JOIN organizations AS o ON o.id = om.org_id WHERE om.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" AND om.org_id = ", Id(org_id))
        .push(" AND o.deleted_at IS NULL AND o.is_system = false")
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str());
    match scope.fetch_optional(sql).await? {
        Some(row) => role(&row, 0).map(Some),
        None => Ok(None),
    }
}

/// Organization of a live invitation matching `token_hash` at `now`.
pub(super) async fn org_of_live_invitation(
    scope: &mut Scope<'_>,
    token_hash: &str,
    now: i64,
    replacing: Option<&str>,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT i.org_id FROM invitations AS i \
         JOIN workspaces AS t ON t.id = i.workspace_id \
         JOIN organizations AS o ON o.id = t.org_id WHERE i.token_hash = ",
    );
    sql.bind(token_hash);
    crate::invitations::push_live_but_for(&mut sql, now, replacing);
    crate::invitations::push_maker_in_use(&mut sql);
    sql.push(super::IN_USE)
        .push(&scope.same_organization(&[("i", "t")]));
    scope.first(sql).await
}

/// Trashed non-system workspaces whose deletion expired under `cutoff`.
pub(super) async fn workspaces_to_purge_in(
    scope: &mut Scope<'_>,
    cutoff: &crate::entitlements::TrashCutoff,
) -> Result<Vec<(String, String)>, StoreError> {
    let mut sql = scope.sql(
        "SELECT org_id, id FROM workspaces WHERE is_system = false \
         AND deleted_at IS NOT NULL AND ",
    );
    cutoff.push_expired(&mut sql, "workspaces.org_id", "workspaces.deleted_at");
    sql.push(" ORDER BY org_id, id");
    scope.all(sql).await
}

/// Required OIDC provider identifier for `user_id` in `org_id`, if any.
pub(super) async fn required_provider_for(
    scope: &mut Scope<'_>,
    user_id: &str,
    org_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT p.id FROM oidc_providers AS p \
         JOIN organizations AS o ON o.id = p.org_id WHERE p.org_id = ",
    );
    sql.bind(Id(org_id))
        .push_bind(" AND p.sso_required = ", true)
        .push(
            " AND o.deleted_at IS NULL AND o.is_system = false \
             AND (EXISTS (SELECT 1 FROM organization_members AS om \
             WHERE om.org_id = p.org_id AND om.user_id = ",
        )
        .bind(Id(user_id))
        .push(
            ") OR EXISTS (SELECT 1 FROM workspace_members AS wm \
             JOIN workspaces AS t ON t.id = wm.workspace_id \
             WHERE t.org_id = p.org_id AND t.deleted_at IS NULL AND wm.user_id = ",
        )
        .bind(Id(user_id))
        .push("))");
    scope.first(sql).await
}
