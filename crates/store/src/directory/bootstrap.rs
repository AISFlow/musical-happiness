//! Single-snapshot reads for session bootstrap and account-wide `'Today'` workspaces.

use fvoci_model::{OrgKind, User, UserSettings, UserWorkspace, WorkspaceRole};

use super::session_taken::{Making, memberships_of};
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::users;

/// Pending email change address for `user_id` still valid at `now`, read inside `scope`.
pub(crate) async fn email_change_of_in(
    scope: &mut Scope<'_>,
    user_id: &str,
    now: i64,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT new_email FROM email_changes WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(" AND expires_at > ", Time(now));
    scope.first(sql).await
}

/// What [`crate::Store::session_bootstrap`] reads in one snapshot of the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapRead {
    /// The signed-in user record as stored (password hash still present for `Me::of`).
    pub user: User,
    /// Pending unconfirmed email address, if any has not expired at `now`.
    pub pending_email: Option<String>,
    /// The user's workspaces; empty when `user.processing_suspended_at.is_some()`.
    pub workspaces: Vec<UserWorkspace>,
    /// The user's settings; defaults when `user.processing_suspended_at.is_some()`.
    pub settings: UserSettings,
}

/// One workspace membership with its organization's name, for account-wide `'Today'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountTodayWorkspace {
    /// Workspace identifier.
    pub id: String,
    /// Owning organization identifier.
    pub org_id: String,
    /// Owning organization name (empty for personal spaces).
    pub org_name: String,
    /// Whether the owning organization is shared or personal.
    pub kind: OrgKind,
    /// Workspace title.
    pub name: String,
    /// Caller's role in the workspace.
    pub role: WorkspaceRole,
    /// Whether an unfulfilled SSO requirement keeps the workspace locked.
    pub sso_required: bool,
    /// Whether an unconfirmed password keeps the personal space locked.
    pub password_required: bool,
}

/// User settings and workspace memberships read together for account-wide `'Today'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountTodayWorkspaces {
    /// Caller's stored settings (for time-zone resolution).
    pub settings: UserSettings,
    /// Workspaces in the canonical order of [`crate::Store::workspaces_of_user`].
    pub workspaces: Vec<AccountTodayWorkspace>,
}

/// Reads the user, pending email change, workspaces, and settings in one `scope`.
pub(super) async fn read_bootstrap(
    scope: &mut Scope<'_>,
    user_id: &str,
    making: Making<&str>,
    now: i64,
) -> Result<BootstrapRead, StoreError> {
    let user = users::get_user_by_id(scope, user_id).await?;
    let pending_email = email_change_of_in(scope, user_id, now).await?;
    if user.processing_suspended_at.is_some() {
        return Ok(BootstrapRead {
            user,
            pending_email,
            workspaces: Vec::new(),
            settings: UserSettings::default(),
        });
    }
    let memberships = memberships_of(scope, user_id).await?;
    let workspaces = memberships
        .into_iter()
        .map(|membership| membership.listed_for(making))
        .collect();
    let settings = users::stored_settings(scope, user_id).await?;
    Ok(BootstrapRead {
        user,
        pending_email,
        workspaces,
        settings,
    })
}

/// Reads the user's settings and workspaces with organization names in one `scope`.
pub(super) async fn read_account_today_workspaces(
    scope: &mut Scope<'_>,
    user_id: &str,
    making: Making<&str>,
) -> Result<AccountTodayWorkspaces, StoreError> {
    let settings = users::stored_settings(scope, user_id).await?;
    let memberships = memberships_of(scope, user_id).await?;
    let workspaces = memberships
        .into_iter()
        .map(|mut membership| {
            let org_name = std::mem::take(&mut membership.org_name);
            let listed = membership.listed_for(making);
            AccountTodayWorkspace {
                id: listed.id,
                org_id: listed.org_id,
                org_name,
                kind: listed.kind,
                name: listed.name,
                role: listed.role,
                sso_required: listed.sso_required,
                password_required: listed.password_required,
            }
        })
        .collect();
    Ok(AccountTodayWorkspaces {
        settings,
        workspaces,
    })
}
