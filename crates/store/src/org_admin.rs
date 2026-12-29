//! What an organization's administrators change of it: its name and settings, the
//! roles of its members, and its workspaces (made, renamed, put in the trash, brought
//! back, removed for good). And their stepping into a workspace as its administrator,
//! and out again.
//!
//! Every statement here names the organization itself: the handle's
//! ([`Tenant::Org`](crate::Tenant::Org)). What is changed is recorded in the audit log
//! in the same transaction.

mod joinings;
mod members;
mod org_workspaces;

use fvoci_model::{AuditAction, OrgRole, Organization, OrganizationPatch, WorkspaceRole};

pub(crate) use self::joinings::{leave_joinings, membership, revoke_joinings};
pub use self::members::OrgMembersFilter;
use crate::audit::{self, AuditActor, AuditEntry};
use crate::db::{Id, LockRank, OrganizationHeld, Row, RowLock, Scope, Time};
use crate::error::{StoreError, Taken};
use crate::{Store, directory, users};
pub(crate) use org_workspaces::remove_workspace;
pub use org_workspaces::{Joining, WorkspaceTrashing};

/// What became of a change of a member's role in the organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgRoleChange {
    /// The member has the role now; the organizations's administrator they were no
    /// longer, they are out of the workspaces they had joined as one.
    Done,
    /// The user is no member of the organization.
    NotAMember,
    /// The member is the organization's last administrator, who stays one.
    LastAdmin,
}

impl Store {
    /// The handle's organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such organization in use.
    pub async fn organization(&self) -> Result<Organization, StoreError> {
        self.with_conn(organization).await
    }

    /// Changes the name of the handle's organization, and whether its boards may be read
    /// by a public link, copied out of it or given to personal API tokens, on behalf of
    /// `actor_id`; what the patch leaves out stays. A change of any of the three is
    /// recorded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such organization in use.
    pub async fn update_organization(
        &self,
        patch: &OrganizationPatch,
        actor_id: &str,
    ) -> Result<Organization, StoreError> {
        self.transaction(async |scope| {
            let (before, _) = held_by_admin(scope, actor_id).await?;
            if patch.hide_form_badge == Some(true) && !before.hide_form_badge {
                crate::entitlements::require_hide_form_badge(scope).await?;
            }
            let changes_access = patch
                .public_links
                .is_some_and(|on| on != before.public_links)
                || patch
                    .allow_copy_out
                    .is_some_and(|on| on != before.allow_copy_out)
                || patch
                    .allow_api_tokens
                    .is_some_and(|on| on != before.allow_api_tokens);
            let mut sql = scope.sql("UPDATE organizations SET updated_at = ");
            if !changes_access {
                sql.changing_no_access();
            }
            sql.bind(Time(scope.now_millis()));
            if let Some(name) = &patch.name {
                sql.push_bind(", name = ", name);
            }
            if let Some(public_links) = patch.public_links {
                sql.push_bind(", public_links = ", public_links);
            }
            if let Some(allow_copy_out) = patch.allow_copy_out {
                sql.push_bind(", allow_copy_out = ", allow_copy_out);
            }
            if let Some(allow_api_tokens) = patch.allow_api_tokens {
                sql.push_bind(", allow_api_tokens = ", allow_api_tokens);
            }
            if let Some(hide_form_badge) = patch.hide_form_badge {
                sql.push_bind(", hide_form_badge = ", hide_form_badge);
            }
            sql.push_bind(" WHERE id = ", scope.org()?);
            scope.execute(sql).await?;
            record_org_toggles(scope, actor_id, &before, patch).await?;
            organization(scope).await
        })
        .await
    }

    /// Records in the handle's organization's audit log that `actor_id` copied
    /// `container_id` out to another organization or personal space. Locks the
    /// organization row (`FOR SHARE`) and re-checks `allow_copy_out` atomically so
    /// concurrent admin disabling blocks the copy. Intentionally omits the destination
    /// organization or personal-space ID to protect cross-org privacy.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::CopyOutDisabled`] if `allow_copy_out` is currently disabled,
    /// [`StoreError::NotFound`] if the organization is no longer live,
    /// [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn record_container_copied_out(
        &self,
        actor_id: &str,
        container_id: &str,
    ) -> Result<(), StoreError> {
        let entry = AuditEntry::new("", actor_id, AuditAction::ContainerCopiedOut, container_id);
        self.transaction(async |scope| {
            let org_key = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql = scope
                .sql("SELECT allow_copy_out FROM organizations WHERE deleted_at IS NULL AND id = ");
            sql.bind(scope.org()?);
            sql.push_lock(scope.row_lock(LockRank::Organization, &org_key, RowLock::Share));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Err(StoreError::not_found("organization"));
            };
            if !row.bool(0)? {
                return Err(StoreError::CopyOutDisabled);
            }
            audit::record_entry(scope, &entry).await
        })
        .await
    }

    /// Gives a member of the handle's organization a role in it, on behalf of
    /// `actor_id`, and records it. An administrator who is made a member is taken out of
    /// every workspace they had joined as the organization's administrator, each of
    /// which records it (`end_joining`). The last administrator stays one.
    ///
    /// Changes of roles, and joinings, are made one at a time in an organization: of
    /// two administrators who make each other members at once, one is refused.
    ///
    /// In the instance's own organization (the oldest, the only one of a single
    /// install) its administrators are the instance's: who is made one administers the
    /// instance too, and who stops stops administering it, unless they are its last
    /// administrator, which refuses the change. In another, a role is its own alone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such organization in use.
    pub async fn set_org_role(
        &self,
        user_id: &str,
        role: OrgRole,
        actor_id: &str,
    ) -> Result<OrgRoleChange, StoreError> {
        self.transaction(async |scope| {
            // The instance's row first, as a change of who administers the instance
            // takes it: the two are one role for now (`members::follow_instance_role`).
            let held_instance = users::lock_instance(scope).await?;
            let the_instances = directory::is_the_instances_organization(scope).await?;
            let (org, _) = held_by_admin(scope, actor_id).await?;
            let Some(current) = org_role_of(scope, user_id).await? else {
                return Ok(OrgRoleChange::NotAMember);
            };
            if current == role {
                return Ok(OrgRoleChange::Done);
            }
            if current == OrgRole::Admin && !another_admin(scope, user_id).await? {
                return Ok(OrgRoleChange::LastAdmin);
            }
            // The administrators of the instance's own organization are the
            // instance's for now (`members::follow_instance_role`): who becomes one
            // administers the instance, and who stops does not, or they would make
            // themselves, or anybody, its administrator again past this log. Of
            // another organization, a role is that organization's alone.
            if the_instances
                && !users::follow_org_role(scope, held_instance, user_id, role, actor_id).await?
            {
                return Ok(OrgRoleChange::LastAdmin);
            }
            let actor = AuditActor::Person(actor_id.to_owned());
            change_org_role(scope, &org.id, user_id, role, &actor).await?;
            Ok(OrgRoleChange::Done)
        })
        .await
    }
}

/// Records organization-level audit entries for every boolean toggle changed by `p`.
async fn record_org_toggles(
    scope: &mut Scope<'_>,
    actor_id: &str,
    b: &Organization,
    p: &OrganizationPatch,
) -> Result<(), StoreError> {
    use AuditAction as A;
    let mut actions = Vec::new();
    let mut push = |next: Option<bool>, prev: bool, on: A, off: A| {
        if let Some(val) = next
            && val != prev
        {
            actions.push(if val { on } else { off });
        }
    };
    push(
        p.public_links,
        b.public_links,
        A::PublicLinksEnabled,
        A::PublicLinksDisabled,
    );
    push(
        p.allow_copy_out,
        b.allow_copy_out,
        A::CopyOutEnabled,
        A::CopyOutDisabled,
    );
    push(
        p.allow_api_tokens,
        b.allow_api_tokens,
        A::ApiTokensEnabled,
        A::ApiTokensDisabled,
    );
    push(
        p.hide_form_badge,
        b.hide_form_badge,
        A::FormBadgeHidden,
        A::FormBadgeShown,
    );
    for action in actions {
        audit::record_entry(scope, &AuditEntry::new("", actor_id, action, &b.id)).await?;
    }
    Ok(())
}

/// The handle's organization as it is stored.
async fn organization(scope: &mut Scope<'_>) -> Result<Organization, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, name, public_links, allow_copy_out, default_workspace_id, \
         allow_api_tokens, hide_form_badge FROM organizations WHERE id = ",
    );
    sql.bind(scope.org()?)
        .push(" AND deleted_at IS NULL AND is_system = false");
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("organization"))?;
    let id = row.id(0)?;
    let can_hide_form_badge = crate::entitlements::can_hide_form_badge(scope, &id).await?;
    Ok(Organization {
        id,
        name: row.text(1)?,
        public_links: row.bool(2)?,
        allow_copy_out: row.bool(3)?,
        allow_api_tokens: row.bool(5)?,
        hide_form_badge: row.bool(6)?,
        can_hide_form_badge,
        default_workspace_id: row.id(4)?,
    })
}

/// Gives a member of the handle's organization (`org_id`) a role in it on behalf of
/// `actor_id`, and records it; who stops administering it is taken out of what they
/// joined as its administrator, each joining recorded (`revoke_joinings`). The one way
/// a role in the organization changes, through its route or the instance's
/// (`members::follow_instance_role`): no role in a workspace changes with it, as an
/// administrator of the organization enters a workspace only by a joining on the record.
pub(crate) async fn change_org_role(
    scope: &mut Scope<'_>,
    org_id: &str,
    user_id: &str,
    role: OrgRole,
    actor: &AuditActor,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE organization_members SET role = ");
    sql.bind(role.as_str())
        .push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND user_id = ", Id(user_id));
    scope.execute(sql).await?;
    let action = match role {
        OrgRole::Admin => AuditAction::OrgAdminGranted,
        OrgRole::Member => AuditAction::OrgAdminRemoved,
    };
    let entry = AuditEntry::by(actor, "", action, org_id).with_subject(user_id);
    audit::record_entry(scope, &entry).await?;
    if role != OrgRole::Admin {
        revoke_joinings(scope, user_id, actor).await?;
    }
    Ok(())
}

/// Holds the handle's organization's row ([`hold_organization_row`]) and reads it:
/// [`StoreError::NotFound`] if it is not in use. A job that must also work on an
/// organization no longer in use, as emptying its trash does, holds the row alone.
pub(crate) async fn lock_organization<'c>(
    scope: &mut Scope<'c>,
) -> Result<(Organization, OrganizationHeld<'c>), StoreError> {
    let held = hold_organization_row(scope).await?;
    Ok((organization(scope).await?, held))
}

/// Holds the handle's organization's row to the end of the transaction, whether it is
/// in use or not: the changes of who administers it, of its workspaces and of the
/// boards they hold, are made one at a time.
pub(crate) async fn hold_organization_row<'c>(
    scope: &mut Scope<'c>,
) -> Result<OrganizationHeld<'c>, StoreError> {
    let org_key = scope.org_id().unwrap_or_default();
    let mut sql = scope.sql("SELECT id FROM organizations WHERE id = ");
    sql.bind(scope.org()?);
    // Not FOR UPDATE: what refers to the organization (a member, a workspace, a record)
    // is still added meanwhile; only another holder of this lock waits.
    sql.push_lock(scope.row_lock(LockRank::Organization, &org_key, RowLock::NoKeyUpdate));
    scope.fetch_optional(sql).await?;
    Ok(OrganizationHeld::new())
}

/// Holds the handle's organization's row as [`lock_organization`] does, for a change
/// `actor_id` makes as its administrator: one who stopped being one meanwhile changes
/// nothing, as if the organization were not there.
pub(crate) async fn held_by_admin<'c>(
    scope: &mut Scope<'c>,
    actor_id: &str,
) -> Result<(Organization, OrganizationHeld<'c>), StoreError> {
    let (org, held) = lock_organization(scope).await?;
    if org_role_of(scope, actor_id).await? == Some(OrgRole::Admin) {
        Ok((org, held))
    } else {
        Err(StoreError::not_found("organization"))
    }
}

/// Holds the handle's organization's row and tells whether `user_id` administers the
/// workspace: a manager of a board who stopped being one meanwhile gives no role on it.
pub(crate) async fn still_workspace_admin(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let _ = lock_organization(scope).await?;
    Ok(matches!(
        membership(scope, workspace_id, user_id).await?,
        Some((WorkspaceRole::Admin, _))
    ))
}

/// What the user is in the handle's organization; `None` for no member.
pub(crate) async fn org_role_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Option<OrgRole>, StoreError> {
    let mut sql = scope.sql("SELECT role FROM organization_members WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND user_id = ", Id(user_id));
    match scope.fetch_optional(sql).await? {
        Some(row) => role(&row, 0).map(Some),
        None => Ok(None),
    }
}

/// Whether the user is the last administrator of the handle's organization whose
/// account is in use. The organization's row is held to the end of the transaction.
pub(crate) async fn is_last_org_admin(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    lock_organization(scope).await?;
    Ok(org_role_of(scope, user_id).await? == Some(OrgRole::Admin)
        && !another_admin(scope, user_id).await?)
}

/// Whether the handle's organization has an administrator besides the user whose
/// account is in use and not processing-suspended.
async fn another_admin(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM organization_members AS om JOIN users AS u ON u.id = om.user_id \
         WHERE u.deleted_at IS NULL AND u.processing_suspended_at IS NULL AND om.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND om.role = ", OrgRole::Admin.as_str())
        .push_bind(" AND om.user_id <> ", Id(user_id))
        .push(" LIMIT 1");
    scope.exists(sql).await
}

/// Reads the violation of the unique index of the names of the workspaces in use.
pub(crate) fn name_taken(error: StoreError) -> StoreError {
    match error {
        StoreError::Database(error)
            if error
                .as_database_error()
                .is_some_and(sqlx::error::DatabaseError::is_unique_violation) =>
        {
            StoreError::Conflict(Taken::WorkspaceName)
        }
        other => other,
    }
}

/// Reads a role from a column.
fn role<R: std::str::FromStr<Err = fvoci_model::UnknownRole>>(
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
