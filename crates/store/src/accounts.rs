//! Making an account and letting it in: the one place where a user's row is stored and
//! where a user becomes a member of an organization and of a workspace of it.
//!
//! Whoever signs up with the name of an organization, whoever accepts an invitation without an
//! account, and whoever a provider vouches for the first time all get their account
//! here (`insert_account`) and are let in here (`join_organization`,
//! `join_workspace`). An account's own space is made with its row, in the same
//! transaction: no account is without one. Whoever signs up without the name of an
//! organization gets that and nothing else (`alone`), and starts an organization
//! later, as an account that is there ([`Store::start_organization`]).

mod founding;

pub use founding::{Founding, FoundingPolicy, StartedOrganization};
pub(crate) use founding::{OrgPlace, alone, found, found_first_or_new};

use fvoci_model::{
    AdminPrivilegeChannel, InstanceRole, OrgRole, User, Workspace, WorkspaceRole, new_id,
};

use crate::account_origin::{self, Origin};
use crate::db::{Id, Scope, Sql, Time};
use crate::error::{StoreError, Taken};
use crate::operator_compliance::{
    self, AgeConfirmation, NewAdminPrivilege, NewConsent, PrivilegeChange,
};
use crate::users;
use crate::{Store, entitlements, handles, signups, workspaces};
#[cfg(any(test, feature = "test-util"))]
use founding::become_first;

/// The space of an account: the organization that is the account's own, and its one
/// workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnSpace {
    /// The organization, of the kind `personal`.
    pub org_id: String,
    /// The one workspace of that organization.
    pub workspace_id: String,
}

/// A workspace of the scope's organization that a user is let into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which<'a> {
    /// The workspace with this identifier.
    Workspace(&'a str),
    /// The organization's default workspace.
    DefaultWorkspace,
}

impl Store {
    /// Stores a user past the ways in, for a test: the first of the instance as its
    /// administrator, and, through a handle that names an organization, as a member of
    /// it and of its default workspace (an administrator of both if of the instance).
    ///
    /// # Errors
    ///
    /// As [`Store::sign_up`] for the account.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn create_user(&self, user: &mut User) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let role = become_first(scope).await?;
            insert_account(scope, user, role, None).await?;
            if scope.has_org() {
                let (org_role, workspace_role) = match role {
                    InstanceRole::Administrator => (OrgRole::Admin, WorkspaceRole::Admin),
                    InstanceRole::User => (OrgRole::Member, WorkspaceRole::Member),
                };
                join_organization(scope, &user.id, org_role).await?;
                join_workspace(scope, Which::DefaultWorkspace, &user.id, workspace_role).await?;
            }
            Ok(())
        })
        .await
    }
}

/// Stores the row of a new account: `user` with the current time as creation and
/// modification time, not deleted, and an administrator of the instance if `role` says
/// so, whatever the caller put there; an account that chose no handle (an empty
/// `username`) is given the first free one its address makes that is not
/// `skip_handle` ([`handles::settle`]).
/// Of its other members the identifier, the names, the email address and the password
/// hash are stored. And the account's own space
/// ([`make_own_space`]), whatever organization the scope reaches, which is returned.
///
/// # Errors
///
/// Returns [`StoreError::Conflict`] if another user, deleted or not, or a registration
/// whose address is not confirmed yet and that has not ended, has the name or the email
/// address in any letter case, or a link that gives an account its address back holds
/// the address; and [`StoreError::InvalidId`] if the identifier is not one.
pub(crate) async fn insert_account(
    scope: &mut Scope<'_>,
    user: &mut User,
    role: InstanceRole,
    skip_handle: Option<&str>,
) -> Result<OwnSpace, StoreError> {
    insert_account_from(scope, user, role, Origin::Direct, skip_handle).await
}

/// Stores the row of a new account as [`insert_account`] does, and how it came to be
/// (`origin`, [`account_origin::record`]): its consent is recorded as collected there.
pub(crate) async fn insert_account_from(
    scope: &mut Scope<'_>,
    user: &mut User,
    role: InstanceRole,
    origin: Origin,
    skip_handle: Option<&str>,
) -> Result<OwnSpace, StoreError> {
    let consent_source = origin.consent_source();
    let now = scope.now_millis();
    signups::claim_account_names(scope).await?;
    handles::settle(scope, &mut user.username, &user.email, skip_handle).await?;
    if let Some(taken) = signups::signup_has_names(scope, &user.username, &user.email, now).await? {
        return Err(StoreError::Conflict(taken));
    }
    // An address a link may give back to the account that had it is that account's.
    if crate::email_revert::holds(scope, &user.email, None, now).await? {
        return Err(StoreError::Conflict(Taken::Email));
    }
    user.created_at = now;
    user.updated_at = now;
    user.deleted_at = None;
    user.is_admin = role == InstanceRole::Administrator;
    user.display_name = user.name.shown();
    users::insert_user_row(scope, user).await?;
    account_origin::record(scope, &user.id, origin).await?;
    if role == InstanceRole::Administrator {
        operator_compliance::record_admin_privilege_in_tx(
            scope,
            &NewAdminPrivilege {
                actor_user_id: None,
                actor_channel: AdminPrivilegeChannel::Bootstrap,
                target_user_id: &user.id,
                change: PrivilegeChange::Grant,
                reason: "first user bootstrap",
                client_ip: "",
                created_at: now,
            },
        )
        .await?;
    }
    if user.terms_accepted_at.is_some()
        || user.privacy_accepted_at.is_some()
        || user.age_confirmed_at.is_some()
    {
        let consented_at = user
            .terms_accepted_at
            .or(user.privacy_accepted_at)
            .or(user.age_confirmed_at)
            .unwrap_or(now);
        operator_compliance::record_user_consent_in_tx(
            scope,
            &NewConsent {
                user_id: &user.id,
                terms_version: user.terms_version.as_deref().unwrap_or_default(),
                privacy_version: user.privacy_version.as_deref().unwrap_or_default(),
                age_confirmation: if user.age_confirmed_at.is_some() {
                    AgeConfirmation::Confirmed
                } else {
                    AgeConfirmation::NotConfirmed
                },
                source: consent_source,
                created_at: consented_at,
            },
        )
        .await?;
    }
    make_own_space(scope, &user.id).await
}

/// Makes the space of the account `user_id`, whose row this transaction stored: an
/// organization of the kind `personal` and its one workspace, neither with a name,
/// and the account the administrator of both, as who owns them. The workspace invites
/// no guests. One account owns one organization, which the schema holds.
///
/// The space is another organization than the one the scope reaches (the one the
/// account signs up for, is invited into or signs in to): it is stored as itself
/// ([`Scope::in_new_organization`]), and nothing of it is the scope's organization's.
async fn make_own_space(scope: &mut Scope<'_>, user_id: &str) -> Result<OwnSpace, StoreError> {
    let org_id = new_id();
    let workspace = Workspace {
        id: new_id(),
        guest_invitations: false,
        ..Workspace::default()
    };
    scope
        .in_new_organization(&org_id, async |scope| {
            let org = scope.org()?;
            workspaces::insert_own_space(scope, org, user_id, &workspace).await?;
            join_organization(scope, user_id, OrgRole::Admin).await?;
            let which = Which::Workspace(&workspace.id);
            join_workspace(scope, which, user_id, WorkspaceRole::Admin).await?;
            Ok(())
        })
        .await?;
    Ok(OwnSpace {
        org_id,
        workspace_id: workspace.id,
    })
}

/// Removes the registration that waits at `email`, the address the organization's
/// provider vouches for as it signs somebody in, if it was made by a link of the
/// organization: its name is free, and the use it took of the link given back.
pub(crate) async fn discard_signup_at(
    scope: &mut Scope<'_>,
    email: &str,
) -> Result<(), StoreError> {
    if let Some(signup_id) = signups::discard_at_address(scope, email).await? {
        tracing::info!(
            signup_id,
            org_id = scope.org_id(),
            "a registration that waited went with a sign-in through the provider"
        );
    }
    Ok(())
}

/// Makes way for the account of a person the organization's provider vouches for at
/// `email`: the registration that waits at the address by a link of the organization
/// goes, and the address is asked of the accounts once the names are held, where a
/// registration confirmed a moment ago is one. The registration before the names, as
/// its confirmation takes them.
///
/// # Errors
///
/// Returns [`StoreError::Conflict`] with [`Taken::Email`] if an account has the
/// address as its own.
pub(crate) async fn take_address_from_signup(
    scope: &mut Scope<'_>,
    email: &str,
) -> Result<(), StoreError> {
    discard_signup_at(scope, email).await?;
    signups::claim_account_names(scope).await?;
    if users::has_address(scope, email).await? {
        return Err(StoreError::Conflict(Taken::Email));
    }
    Ok(())
}

/// Makes the user a member of the scope's organization in `role`, unless they are one,
/// whatever as; says whether they joined. Two at once for the same user both succeed,
/// and one of them joins; a new member only while the plan allows one more.
pub(crate) async fn join_organization(
    scope: &mut Scope<'_>,
    user_id: &str,
    role: OrgRole,
) -> Result<bool, StoreError> {
    entitlements::room_for_member(scope, user_id).await?;
    let now = scope.now_millis();
    let mut sql =
        scope.sql("INSERT INTO organization_members (org_id, user_id, role, created_at) VALUES (");
    sql.bind(scope.org()?)
        .push_bind(", ", Id(user_id))
        .push_bind(", ", role.as_str())
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT DO NOTHING");
    let joined = scope.execute(sql).await? > 0;
    if joined {
        crate::webhook_outbox::note_member(scope, user_id, Some(role), user_id).await?;
    }
    Ok(joined)
}

/// Makes the user a member, in `role`, of a workspace in use of the scope's
/// organization, unless they are a member of it, whatever as; says whether they joined.
///
/// # Errors
///
/// Returns [`StoreError::NotFound`] if the organization has no such workspace in use,
/// and [`StoreError::Corrupt`] if it has no default workspace in use, which is broken:
/// nobody is to end up in an organization and in no workspace of it.
pub(crate) async fn join_workspace(
    scope: &mut Scope<'_>,
    which: Which<'_>,
    user_id: &str,
    role: WorkspaceRole,
) -> Result<bool, StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO workspace_members (workspace_id, user_id, role, created_at) SELECT t.id, ",
    );
    sql.bind(Id(user_id))
        .push_bind(", ", role.as_str())
        .push_bind(", ", Time(now))
        .push(" FROM ");
    push_workspace(&mut sql, scope, which)?;
    sql.push(" ON CONFLICT DO NOTHING");
    if scope.execute(sql).await? > 0 {
        return Ok(true);
    }
    // A member already, or no such workspace to be let into.
    let mut sql = scope.sql("SELECT 1 FROM ");
    push_workspace(&mut sql, scope, which)?;
    if scope.exists(sql).await? {
        return Ok(false);
    }
    Err(match which {
        Which::Workspace(_) => StoreError::not_found("workspace"),
        Which::DefaultWorkspace => StoreError::Corrupt {
            column: "default_workspace_id",
            reason: "the organization has no default workspace in use".to_owned(),
        },
    })
}

/// Pushes the workspace `t` that `which` names, of the scope's organization and in use:
/// what follows `FROM`, with its conditions.
fn push_workspace(sql: &mut Sql, scope: &Scope<'_>, which: Which<'_>) -> Result<(), StoreError> {
    match which {
        Which::Workspace(workspace_id) => {
            sql.push_bind("workspaces AS t WHERE t.id = ", Id(workspace_id))
                .push_bind(" AND t.org_id = ", scope.org()?);
        }
        Which::DefaultWorkspace => {
            sql.push_bind(
                "organizations AS o JOIN workspaces AS t ON t.id = o.default_workspace_id \
                 WHERE o.id = ",
                scope.org()?,
            );
        }
    }
    sql.push(" AND t.deleted_at IS NULL");
    Ok(())
}
