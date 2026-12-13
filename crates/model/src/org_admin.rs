//! What an organization's administrators see and change of it: the organization, its
//! members, its workspaces, and the audit log.

mod audit;

use serde::{Deserialize, Serialize};

use crate::organization::{OrgRole, WorkspaceRole};
use crate::person_name::PersonName;
pub use audit::{
    AuditAction, AuditPerson, AuditRecord, AuditRecordActor, AuditSettingChange,
    UnknownAuditAction, UnknownAuditSettingChange,
};

/// An organization as its administrators see it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Organization carries independent wire boolean policy and capability flags"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Organization {
    /// The organization's identifier.
    pub id: String,
    /// The organization's name; empty if it was given none.
    pub name: String,
    /// Whether its boards may be read by a public link. Off, every link is closed and
    /// none is made; on again, the links made before open again.
    pub public_links: bool,
    /// Whether members may copy boards, wikis, and courses out of this organization
    /// into another organization or into their personal space.
    #[serde(default = "default_true")]
    pub allow_copy_out: bool,
    /// Whether members may give its workspaces to personal API tokens, while it takes
    /// only sessions made through its provider. One that takes any session lets them
    /// whatever this says.
    #[serde(default)]
    pub allow_api_tokens: bool,
    /// Whether the organization hides the "Powered by fvoci" badge on its public forms.
    /// Effective only while `can_hide_form_badge` is granted by the organization's plan.
    #[serde(default)]
    pub hide_form_badge: bool,
    /// Whether the organization's plan currently grants `can_hide_form_badge`.
    #[serde(default)]
    pub can_hide_form_badge: bool,
    /// The workspace somebody who joins the organization gets into. It cannot be
    /// deleted.
    pub default_workspace_id: String,
}

const fn default_true() -> bool {
    true
}

/// A change of an organization: what is left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrganizationPatch {
    /// The new name, at most [`MAX_NAME_CHARS`] characters; may be empty.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether boards may be read by a public link.
    #[serde(default)]
    pub public_links: Option<bool>,
    /// Whether members may copy containers out to external organizations or personal spaces.
    #[serde(default)]
    pub allow_copy_out: Option<bool>,
    /// Whether members may give its workspaces to personal API tokens while it takes
    /// only sessions made through its provider. Switched off, the tokens that reach
    /// them open nothing of it until it is switched on again.
    #[serde(default)]
    pub allow_api_tokens: Option<bool>,
    /// Whether to hide the "Powered by fvoci" badge on public intake forms. Turning it
    /// on requires `can_hide_form_badge`; turning it off is always allowed.
    #[serde(default)]
    pub hide_form_badge: Option<bool>,
}

/// The most characters a name of an organization or a workspace has.
pub const MAX_NAME_CHARS: usize = 100;

/// A member of an organization, as its administrators list them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgMember {
    /// The user's identifier.
    pub user_id: String,
    /// The user's handle.
    pub username: String,
    /// The name the user shows; empty for none.
    pub display_name: String,
    /// The parts of the user's name, and their title and credentials: the
    /// administrators see the user's name.
    #[serde(flatten)]
    pub name: PersonName,
    /// What the user is in the organization.
    pub role: OrgRole,
}

/// The role a member of an organization is given: the body of a change of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgRoleChange {
    /// The role the member is to have from now on.
    pub role: OrgRole,
}

/// A workspace of an organization as its administrators list it: whether or not they
/// are in it, and whether or not it is in the trash. Nothing of what is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgWorkspace {
    /// The workspace's identifier.
    pub id: String,
    /// The workspace's name; empty if it was given none.
    pub name: String,
    /// How many members it has, its guests among them.
    pub member_count: i64,
    /// Whether it is the organization's default workspace, which cannot be deleted.
    pub is_default: bool,
    /// When it was put in the trash, in milliseconds since the epoch; absent while it is
    /// in use.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::positive_millis"
    )]
    #[schema(nullable = false)]
    pub deleted_at: Option<i64>,
    /// What the administrator who asks is in it; `null` for no member.
    pub role: Option<WorkspaceRole>,
    /// Whether the administrator who asks is in it as the organization's administrator,
    /// having joined it as one: leaving gives back what they were before.
    pub joined_as_org_admin: bool,
}

/// The name of a workspace: the body of making one and of renaming one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceName {
    /// The name, 1 to [`MAX_NAME_CHARS`] characters, not only spaces. Spaces around it
    /// are dropped. One workspace in use of the organization has it.
    pub name: String,
}
