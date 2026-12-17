//! Instance administrator role changes and instance-level admin locks.

use fvoci_model::{AdminPrivilegeChannel, InstanceRole, OrgRole, User};

use super::{fetch_users, get_user_by_id, select_users};
use crate::Store;
use crate::audit::AuditActor;
use crate::db::{Id, InstanceHeld, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{self, NewAdminPrivilege, NewOperatorAudit, PrivilegeChange};
use crate::{directory, members};

/// What became of a change to who is an administrator of the instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminChange {
    /// The user is, or is no longer, an administrator: the user as stored now.
    Done(Box<User>),
    /// There is no such user, or the user is deactivated; nothing changed.
    NoSuchUser,
    /// The user is the only administrator and the change would have ended that;
    /// nothing changed.
    LastAdmin,
    /// Who asked is no administrator of the instance, or no longer one by the time the
    /// change was to be made; nothing changed.
    NotAnAdministrator,
}

/// Who asks for a change of the instance's administrators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asker {
    /// An administrator of the instance, who still is one when the change is made.
    Administrator,
    /// The operator, through the administration socket, whom no account stands for.
    Operator,
}

struct RoleChangeAudit<'a> {
    asker: Asker,
    reason: &'a str,
    client_ip: &'a str,
    operator_audit: Option<&'a NewOperatorAudit<'a>>,
}

impl Store {
    /// Makes a user an administrator of the instance, or ends that, unless it would
    /// leave the instance without an administrator. Deactivated users do not count as
    /// administrators.
    ///
    /// The check and the write are one step: of two administrators who give up the role
    /// at once, one is refused.
    ///
    /// Through a handle that names an organization the user's role in it follows, by
    /// the organization's own way (`org_admin::change_org_role`): the instance's
    /// administrators are the organization's, for now. No role in a workspace changes.
    /// Then the organization's last administrator stays one too, and one who stops being
    /// its administrator is taken out of the workspaces they joined as one, on behalf of
    /// `actor_id`, who is recorded doing so.
    ///
    /// `actor_id` asks, and must still administer the instance once the instance's row
    /// is held: a request let in just before they stopped being one changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn set_user_admin(
        &self,
        user_id: &str,
        role: InstanceRole,
        actor_id: &str,
    ) -> Result<AdminChange, StoreError> {
        self.set_user_admin_with_audit(user_id, role, actor_id, "instance admin role updated", "")
            .await
    }

    /// As [`Store::set_user_admin`], recording `reason` and `client_ip` into
    /// `admin_privilege_log` in the same transaction when the administrator status changes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn set_user_admin_with_audit(
        &self,
        user_id: &str,
        role: InstanceRole,
        actor_id: &str,
        reason: &str,
        client_ip: &str,
    ) -> Result<AdminChange, StoreError> {
        self.change_instance_role(
            user_id,
            role,
            actor_id,
            RoleChangeAudit {
                asker: Asker::Administrator,
                reason,
                client_ip,
                operator_audit: None,
            },
        )
        .await
    }

    /// Makes the user an administrator of the instance on the operator's word, as
    /// [`Store::set_user_admin`] does but asked by no administrator: for the
    /// administration socket, the way back in when no administrator can sign in. The
    /// change is recorded as the server operator's, and `operator_audit`, if given, is
    /// committed into `operator_audit_log` in the same transaction when
    /// [`AdminChange::Done`] is returned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn make_admin_by_operator(
        &self,
        user_id: &str,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<AdminChange, StoreError> {
        self.change_instance_role(
            user_id,
            InstanceRole::Administrator,
            user_id,
            RoleChangeAudit {
                asker: Asker::Operator,
                reason: "unix socket make_admin",
                client_ip: "",
                operator_audit,
            },
        )
        .await
    }

    async fn change_instance_role(
        &self,
        user_id: &str,
        role: InstanceRole,
        actor_id: &str,
        audit_ctx: RoleChangeAudit<'_>,
    ) -> Result<AdminChange, StoreError> {
        let is_admin = role == InstanceRole::Administrator;
        let actor = match audit_ctx.asker {
            Asker::Administrator => AuditActor::Person(actor_id.to_owned()),
            Asker::Operator => AuditActor::ServerOperator,
        };
        let (priv_actor, priv_channel) = match audit_ctx.asker {
            Asker::Administrator => (Some(actor_id), AdminPrivilegeChannel::WebAdmin),
            Asker::Operator => (None, AdminPrivilegeChannel::UnixSocket),
        };
        // The instance's organization as it is now, whose administrators are the
        // instance's; asked again in the transaction, after the instance's row is held:
        // were it another by then, nothing is followed into this one. (It cannot be
        // another today: the oldest organization goes with no account, the only way
        // one goes, and a new one is the youngest.)
        let store = match self.instance_organization().await? {
            Some(org_id) => self.for_org(&org_id)?,
            None => self.scoped(crate::Tenant::Unset),
        };
        store
            .transaction(async |scope| {
                lock_instance(scope).await?;
                let follows = directory::is_the_instances_organization(scope).await?;

                let mut sql = select_users(scope);
                sql.push_bind(" AND id = ", Id(user_id));
                let Some(current) = fetch_users(scope, sql).await?.into_iter().next() else {
                    return Ok(AdminChange::NoSuchUser);
                };
                if audit_ctx.asker == Asker::Administrator {
                    let mut sql = scope.sql(
                        "SELECT 1 FROM users WHERE deleted_at IS NULL \
                         AND processing_suspended_at IS NULL AND is_admin = ",
                    );
                    sql.bind(true).push_bind(" AND id = ", Id(actor_id));
                    if !scope.exists(sql).await? {
                        return Ok(AdminChange::NotAnAdministrator);
                    }
                }
                if current.is_admin && !is_admin {
                    if !has_another_active_admin(scope, user_id).await? {
                        return Ok(AdminChange::LastAdmin);
                    }
                    if follows && crate::org_admin::is_last_org_admin(scope, user_id).await? {
                        return Ok(AdminChange::LastAdmin);
                    }
                }
                if current.is_admin != is_admin {
                    if follows {
                        crate::org_admin::lock_organization(scope).await?;
                    }
                    let now = scope.now_millis();
                    let mut sql = scope.sql("UPDATE users SET is_admin = ");
                    sql.bind(is_admin)
                        .push_bind(", updated_at = ", Time(now))
                        .push_bind(" WHERE id = ", Id(user_id));
                    scope.execute(sql).await?;
                    operator_compliance::record_admin_privilege_in_tx(
                        scope,
                        &NewAdminPrivilege {
                            actor_user_id: priv_actor,
                            actor_channel: priv_channel,
                            target_user_id: user_id,
                            change: if is_admin {
                                PrivilegeChange::Grant
                            } else {
                                PrivilegeChange::Revoke
                            },
                            reason: audit_ctx.reason,
                            client_ip: audit_ctx.client_ip,
                            created_at: now,
                        },
                    )
                    .await?;
                    if follows {
                        members::follow_instance_role(scope, user_id, role, &actor).await?;
                    }
                }
                if let Some(entry) = audit_ctx.operator_audit {
                    operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
                }
                let user = get_user_by_id(scope, user_id).await?;
                Ok(AdminChange::Done(Box::new(user)))
            })
            .await
    }
}

/// Holds the instance's row to the end of the transaction: the changes of who
/// administers the instance are made one at a time.
pub(crate) async fn lock_instance<'c>(
    scope: &mut Scope<'c>,
) -> Result<InstanceHeld<'c>, StoreError> {
    let mut sql = scope.sql("SELECT id FROM instance WHERE id = 1");
    sql.push_lock(scope.row_lock(LockRank::Instance, "1", RowLock::Update));
    scope.fetch_optional(sql).await?;
    Ok(InstanceHeld::new())
}

/// Whether another active (not deleted or processing-suspended) instance admin exists.
pub(crate) async fn has_another_active_admin(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM users WHERE deleted_at IS NULL \
         AND processing_suspended_at IS NULL AND is_admin = ",
    );
    sql.bind(true)
        .push_bind(" AND id <> ", Id(user_id))
        .push(" LIMIT 1");
    scope.exists(sql).await
}

/// Makes the user an administrator of the instance if `role` is the organization's
/// administrator, and ends that otherwise, unless they are its last administrator: then
/// nothing changes and the answer is `false`.
pub(crate) async fn follow_org_role<'c>(
    scope: &mut Scope<'c>,
    _held: InstanceHeld<'c>,
    user_id: &str,
    role: OrgRole,
    actor_id: &str,
) -> Result<bool, StoreError> {
    let is_admin = role == OrgRole::Admin;
    if !is_admin {
        let mut sql = scope.sql("SELECT 1 FROM users WHERE is_admin = ");
        sql.bind(true).push_bind(" AND id = ", Id(user_id));
        if !scope.exists(sql).await? {
            return Ok(true);
        }
        if !has_another_active_admin(scope, user_id).await? {
            return Ok(false);
        }
    }
    let now = scope.now_millis();
    let mut sql = scope.sql("UPDATE users SET is_admin = ");
    sql.bind(is_admin)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE id = ", Id(user_id))
        .push_bind(" AND is_admin <> ", is_admin);
    if scope.execute(sql).await? > 0 {
        operator_compliance::record_admin_privilege_in_tx(
            scope,
            &NewAdminPrivilege {
                actor_user_id: Some(actor_id),
                actor_channel: AdminPrivilegeChannel::WebAdmin,
                target_user_id: user_id,
                change: if is_admin {
                    PrivilegeChange::Grant
                } else {
                    PrivilegeChange::Revoke
                },
                reason: "instance organization role change",
                client_ip: "",
                created_at: now,
            },
        )
        .await?;
    }
    Ok(true)
}
