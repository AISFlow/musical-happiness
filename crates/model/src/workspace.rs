//! Workspaces: where the members of an organization work, as the routes under a workspace
//! answer one, and what the web reads of one as its member enters it
//! (`getWorkspaceEntry`): the people, the sidebar and the containers, in one answer.

use serde::{Deserialize, Serialize};

use crate::{CategoryContainers, Container, JsonMap, User};

/// A workspace of an organization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct Workspace {
    /// The workspace's identifier.
    pub id: String,
    /// The workspace's title.
    pub title: String,
    /// Free-form workspace settings.
    #[schema(value_type = Object)]
    pub settings: JsonMap,
    /// The identifier of the user who last modified the workspace.
    pub modified_by: String,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Whether the admins of the workspace's boards may invite guests to them.
    pub guest_invitations: bool,
}

/// A request to turn the invitations of guests to a workspace's boards on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
pub struct GuestInvitationsChange {
    /// Whether the admins of the workspace's boards may invite guests to them.
    pub enabled: bool,
}

impl Default for Workspace {
    /// A workspace with nothing set, in which guests may be invited.
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            settings: JsonMap::new(),
            modified_by: String::new(),
            updated_at: 0,
            guest_invitations: true,
        }
    }
}

/// A workspace as its member enters it: what `getWorkspaceUsers` (without a search)
/// and the list of each kind of container answer, and the member's sidebar, read
/// together.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    /// The people the member sees there, as `getWorkspaceUsers` lists them.
    pub users: Vec<User>,
    /// The member's categories by `sortOrder`, lowest first (the oldest first among
    /// equals), each with the containers filed in it in the order the member gave them;
    /// a guest's hold only the containers they are on.
    pub categories: Vec<CategoryContainers>,
    /// The boards, the wikis, the diaries, the courses and the trips the member lists,
    /// in that order of kinds, and those of a kind as its own list orders them.
    pub containers: Vec<Container>,
}
