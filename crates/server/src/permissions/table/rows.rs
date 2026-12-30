//! The rows of the table: each a case of who, on what board, with which role there, may do
//! exactly what.

use fvoci_model::ContainerRole;

use super::super::ContainerPermission::{Delete, Join, ListMembers, ManageRoles, See, View};
use super::super::ContainerScope::{
    BuiltIn, InvitedOnly, InvitedOnlyTemplate, OpenTemplate, OpenToRead,
};
use super::super::{Actor, ContainerPermission, ContainerScope};
use super::{
    ADMIN, COMMENTER, EDITOR, GUEST, IN_THE_TRASH, MANAGE, MEMBER, NOTHING, ORG_ADMIN_IN_WORKSPACE,
    ORG_ADMIN_JOINED, ORG_ADMIN_ONLY, OUTSIDE_GUEST, REMOVED, STRANGER, VIEWER, WORKSPACE_ADMIN,
};

/// One case: who, on what board, with which role there, may do exactly this.
pub(super) struct Row {
    pub(super) case: &'static str,
    pub(super) actor: Actor,
    pub(super) scope: ContainerScope,
    pub(super) role: Option<ContainerRole>,
    pub(super) allowed: &'static [ContainerPermission],
}

const fn row(
    case: &'static str,
    actor: Actor,
    scope: ContainerScope,
    role: Option<ContainerRole>,
    allowed: &'static [ContainerPermission],
) -> Row {
    Row {
        case,
        actor,
        scope,
        role,
        allowed,
    }
}

pub(super) const ROWS: &[Row] = &[
    // The roles of a board, for a member of its workspace.
    row(
        "a viewer views",
        MEMBER,
        InvitedOnly,
        Some(ContainerRole::Viewer),
        VIEWER,
    ),
    row(
        "a commenter comments",
        MEMBER,
        InvitedOnly,
        Some(ContainerRole::Commenter),
        COMMENTER,
    ),
    row(
        "an editor edits",
        MEMBER,
        InvitedOnly,
        Some(ContainerRole::Editor),
        EDITOR,
    ),
    row(
        "an admin manages",
        MEMBER,
        InvitedOnly,
        Some(ContainerRole::Admin),
        ADMIN,
    ),
    row(
        "a role is the same on an open board",
        MEMBER,
        OpenToRead,
        Some(ContainerRole::Viewer),
        &[See, View, ListMembers, Join],
    ),
    // A workspace is unknown to who is no member of it.
    row(
        "a stranger: no invited-only board",
        STRANGER,
        InvitedOnly,
        None,
        NOTHING,
    ),
    row(
        "a stranger: no open board",
        STRANGER,
        OpenToRead,
        None,
        NOTHING,
    ),
    row(
        "a stranger: no open template",
        STRANGER,
        OpenTemplate,
        None,
        NOTHING,
    ),
    row(
        "a stranger with a stored role: nothing",
        STRANGER,
        InvitedOnly,
        Some(ContainerRole::Admin),
        NOTHING,
    ),
    // Whoever works in the workspace reads and may join its open boards.
    row(
        "a member reads and may join an open board",
        MEMBER,
        OpenToRead,
        None,
        &[See, Join, View, ListMembers],
    ),
    row(
        "a member: no invited-only board",
        MEMBER,
        InvitedOnly,
        None,
        NOTHING,
    ),
    row(
        "a member reads an open template",
        MEMBER,
        OpenTemplate,
        None,
        VIEWER,
    ),
    row(
        "a member: no invited-only template",
        MEMBER,
        InvitedOnlyTemplate,
        None,
        NOTHING,
    ),
    row(
        "an editor of an open template edits it",
        MEMBER,
        OpenTemplate,
        Some(ContainerRole::Editor),
        EDITOR,
    ),
    // A template the server ships with is read and copied by everyone who works there.
    row(
        "a member reads a built-in template",
        MEMBER,
        BuiltIn,
        None,
        VIEWER,
    ),
    row(
        "a guest: no built-in template",
        GUEST,
        BuiltIn,
        None,
        NOTHING,
    ),
    row(
        "a stranger: no built-in template",
        STRANGER,
        BuiltIn,
        None,
        NOTHING,
    ),
    // A guest sees the boards they were invited to, one by one, as no more than an editor.
    row("a guest: no open board", GUEST, OpenToRead, None, NOTHING),
    row(
        "a guest: no open template",
        GUEST,
        OpenTemplate,
        None,
        NOTHING,
    ),
    row(
        "a guest: no invited-only board",
        GUEST,
        InvitedOnly,
        None,
        NOTHING,
    ),
    row(
        "an invited guest views",
        GUEST,
        InvitedOnly,
        Some(ContainerRole::Viewer),
        VIEWER,
    ),
    row(
        "an invited guest edits",
        GUEST,
        InvitedOnly,
        Some(ContainerRole::Editor),
        EDITOR,
    ),
    row(
        "a guest on an open board is no more than invited",
        GUEST,
        OpenToRead,
        Some(ContainerRole::Editor),
        EDITOR,
    ),
    row(
        "a guest stored as admin is an editor: no link, no members",
        GUEST,
        InvitedOnly,
        Some(ContainerRole::Admin),
        EDITOR,
    ),
    row(
        "a guest from outside the organization alike",
        OUTSIDE_GUEST,
        InvitedOnly,
        Some(ContainerRole::Admin),
        EDITOR,
    ),
    // A workspace's administrator lists and manages its boards: sees them, lists and
    // changes their members, deletes and restores them. What is on a board for the
    // invited only they read as its member, and is not there for them otherwise.
    row(
        "a workspace admin manages an invited-only board",
        WORKSPACE_ADMIN,
        InvitedOnly,
        None,
        MANAGE,
    ),
    row(
        "a workspace admin manages an invited-only template",
        WORKSPACE_ADMIN,
        InvitedOnlyTemplate,
        None,
        MANAGE,
    ),
    row(
        "a workspace admin reads, manages and may join an open board",
        WORKSPACE_ADMIN,
        OpenToRead,
        None,
        &[See, Join, View, ListMembers, ManageRoles, Delete],
    ),
    row(
        "a workspace admin reads an open template",
        WORKSPACE_ADMIN,
        OpenTemplate,
        None,
        &[See, View, ListMembers, ManageRoles, Delete],
    ),
    row(
        "a workspace admin who made themselves a viewer reads",
        WORKSPACE_ADMIN,
        InvitedOnly,
        Some(ContainerRole::Viewer),
        &[See, View, ListMembers, ManageRoles, Delete],
    ),
    row(
        "a workspace admin restores a board in the trash",
        WORKSPACE_ADMIN,
        IN_THE_TRASH,
        None,
        MANAGE,
    ),
    row(
        "a workspace admin of no built-in template",
        WORKSPACE_ADMIN,
        BuiltIn,
        None,
        VIEWER,
    ),
    // An organization's administrator manages the organization; a workspace they are no
    // member of is not there for them.
    row(
        "an org admin outside the workspace: nothing",
        ORG_ADMIN_ONLY,
        OpenToRead,
        None,
        NOTHING,
    ),
    row(
        "an org admin outside the workspace, stored as board admin: nothing",
        ORG_ADMIN_ONLY,
        InvitedOnly,
        Some(ContainerRole::Admin),
        NOTHING,
    ),
    row(
        "an org admin in the workspace is what the workspace role is",
        ORG_ADMIN_IN_WORKSPACE,
        OpenToRead,
        None,
        &[See, Join, View, ListMembers],
    ),
    row(
        "an org admin outside the workspace manages none of its boards",
        ORG_ADMIN_ONLY,
        InvitedOnly,
        None,
        NOTHING,
    ),
    // Joined as the workspace's administrator, they are one: a board for the invited
    // only they manage and read as its member alone, which is recorded.
    row(
        "an org admin who joined manages an invited-only board and reads none of it",
        ORG_ADMIN_JOINED,
        InvitedOnly,
        None,
        MANAGE,
    ),
    row(
        "an org admin who joined reads an invited-only board as its member",
        ORG_ADMIN_JOINED,
        InvitedOnly,
        Some(ContainerRole::Viewer),
        &[See, View, ListMembers, ManageRoles, Delete],
    ),
    // Who was removed from the workspace opens nothing with the roles left on its boards.
    row(
        "removed: an admin role left opens nothing",
        REMOVED,
        InvitedOnly,
        Some(ContainerRole::Admin),
        NOTHING,
    ),
    row(
        "removed: an open board is gone",
        REMOVED,
        OpenToRead,
        Some(ContainerRole::Editor),
        NOTHING,
    ),
    row(
        "removed: an open template is gone",
        REMOVED,
        OpenTemplate,
        None,
        NOTHING,
    ),
    // A board in the trash is open to nobody but who was its member.
    row(
        "trash: an open board is no member's",
        MEMBER,
        IN_THE_TRASH,
        None,
        NOTHING,
    ),
    row(
        "trash: its admin brings it back",
        MEMBER,
        IN_THE_TRASH,
        Some(ContainerRole::Admin),
        ADMIN,
    ),
    row(
        "trash: who has left the workspace brings nothing back",
        REMOVED,
        IN_THE_TRASH,
        Some(ContainerRole::Admin),
        NOTHING,
    ),
];
