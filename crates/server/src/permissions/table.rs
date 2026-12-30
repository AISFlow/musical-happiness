//! The table of who may do what: roles × scopes × permissions. Each row is one case of
//! what the product promises, and the whole grant of the case is pinned: a permission a
//! row does not name is one the user does not have.

mod comments;
mod people;
mod rooms;
mod rows;

use fvoci_model::{ContainerRole, OrgRole, WorkspaceRole};

use self::rows::ROWS;
use super::ContainerPermission::{
    CommentCards, Delete, Join, ListMembers, ManageCards, ManageOthersComments, ManageProperties,
    ManageRoles, ManageType, See, Share, View,
};
use super::ContainerScope::{InvitedOnly, InvitedOnlyTemplate, OpenTemplate, OpenToRead};
use super::{
    Actor, ContainerFacts, ContainerPermission, ContainerScope, Grant, grant,
    highest_container_role,
};

const VIEWER: &[ContainerPermission] = &[See, View, ListMembers];
const COMMENTER: &[ContainerPermission] = &[See, View, ListMembers, CommentCards];
const EDITOR: &[ContainerPermission] = &[
    See,
    View,
    ListMembers,
    CommentCards,
    ManageCards,
    ManageProperties,
];
const ADMIN: &[ContainerPermission] = &[
    See,
    View,
    ListMembers,
    CommentCards,
    ManageCards,
    ManageProperties,
    ManageType,
    ManageRoles,
    Delete,
    Share,
    ManageOthersComments,
];
const NOTHING: &[ContainerPermission] = &[];
/// What a workspace's administrator does with a board they have no role on.
const MANAGE: &[ContainerPermission] = &[See, ListMembers, ManageRoles, Delete];

const fn actor(org: Option<OrgRole>, workspace: Option<WorkspaceRole>) -> Actor {
    Actor { org, workspace }
}

pub(super) const MEMBER: Actor = actor(Some(OrgRole::Member), Some(WorkspaceRole::Member));
pub(super) const WORKSPACE_ADMIN: Actor = actor(Some(OrgRole::Member), Some(WorkspaceRole::Admin));
pub(super) const GUEST: Actor = actor(Some(OrgRole::Member), Some(WorkspaceRole::Guest));
pub(super) const OUTSIDE_GUEST: Actor = actor(None, Some(WorkspaceRole::Guest));
pub(super) const ORG_ADMIN_ONLY: Actor = actor(Some(OrgRole::Admin), None);
pub(super) const ORG_ADMIN_IN_WORKSPACE: Actor =
    actor(Some(OrgRole::Admin), Some(WorkspaceRole::Member));
/// An organization's administrator who joined the workspace as its administrator.
const ORG_ADMIN_JOINED: Actor = actor(Some(OrgRole::Admin), Some(WorkspaceRole::Admin));
pub(super) const REMOVED: Actor = actor(Some(OrgRole::Member), None);
pub(super) const STRANGER: Actor = actor(None, None);

const IN_THE_TRASH: ContainerScope = InvitedOnly;

/// Who only manages a board is told that its content is not there; who sees it any
/// other way is told that it is refused.
#[test]
fn who_only_manages_a_board_is_told_its_content_is_not_there() {
    let managed = grant(
        WORKSPACE_ADMIN,
        ContainerFacts {
            team_role: None,
            scope: InvitedOnly,
            role: None,
        },
    );
    for permission in [View, CommentCards, ManageCards, ManageOthersComments, Share] {
        assert!(managed.hides(permission), "{permission:?}");
    }
    for permission in [ManageProperties, ManageType, Join] {
        assert!(!managed.hides(permission), "{permission:?}");
    }
    let open = grant(
        WORKSPACE_ADMIN,
        ContainerFacts {
            team_role: None,
            scope: OpenToRead,
            role: None,
        },
    );
    assert!(
        !open.hides(View),
        "an open board is refused as to any worker"
    );
    let member = grant(
        MEMBER,
        ContainerFacts {
            team_role: None,
            scope: InvitedOnly,
            role: Some(ContainerRole::Viewer),
        },
    );
    assert!(!member.hides(ManageCards), "a viewer is refused");
    let stranger = grant(
        STRANGER,
        ContainerFacts {
            team_role: None,
            scope: InvitedOnly,
            role: None,
        },
    );
    assert!(stranger.hides(Delete), "no board for a stranger");
}

#[test]
fn the_trash_is_open_to_nobody() {
    assert_eq!(OpenToRead.in_the_trash(), IN_THE_TRASH);
    assert_eq!(OpenTemplate.in_the_trash(), InvitedOnlyTemplate);
    assert_eq!(InvitedOnly.in_the_trash(), InvitedOnly);
}

fn exactly(permissions: &[ContainerPermission]) -> Vec<ContainerPermission> {
    ContainerPermission::ALL
        .into_iter()
        .filter(|permission| permissions.contains(permission))
        .collect()
}

fn granted(grant: Grant) -> Vec<ContainerPermission> {
    ContainerPermission::ALL
        .into_iter()
        .filter(|permission| grant.allows(*permission))
        .collect()
}

#[test]
fn every_row_of_the_table_holds() {
    let mut wrong = Vec::new();
    for row in ROWS {
        let got = granted(grant(
            row.actor,
            ContainerFacts {
                team_role: None,
                scope: row.scope,
                role: row.role,
            },
        ));
        let want = exactly(row.allowed);
        if got != want {
            wrong.push(format!("{}: got {got:?}, want {want:?}", row.case));
        }
    }
    assert!(
        wrong.is_empty(),
        "rows that do not hold:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn who_sees_is_who_is_refused_and_who_reads_is_who_sees() {
    // A refusal tells that the board is there: whoever may do anything on it sees it,
    // and whoever reads it sees it.
    for row in ROWS {
        let grant = grant(
            row.actor,
            ContainerFacts {
                team_role: None,
                scope: row.scope,
                role: row.role,
            },
        );
        if grant != Grant::NONE {
            assert!(grant.sees(), "{}: allowed something unseen", row.case);
        }
        if grant.reads() {
            assert!(grant.sees(), "{}: reads what it does not see", row.case);
        }
    }
}

#[test]
fn a_guest_is_given_no_more_than_editor() {
    use super::may_hold;
    for role in [
        ContainerRole::Viewer,
        ContainerRole::Commenter,
        ContainerRole::Editor,
    ] {
        assert!(
            may_hold(WorkspaceRole::Guest, role),
            "a guest may be {role:?}"
        );
    }
    assert!(
        !may_hold(WorkspaceRole::Guest, ContainerRole::Admin),
        "no guest is a board admin"
    );
    assert!(
        may_hold(WorkspaceRole::Member, ContainerRole::Admin),
        "a member may be"
    );
    assert!(
        may_hold(WorkspaceRole::Admin, ContainerRole::Admin),
        "a workspace admin may be"
    );
    assert_eq!(
        highest_container_role(WorkspaceRole::Guest),
        ContainerRole::Editor
    );
    assert_eq!(
        highest_container_role(WorkspaceRole::Member),
        ContainerRole::Admin
    );
    assert_eq!(
        highest_container_role(WorkspaceRole::Admin),
        ContainerRole::Admin
    );
}

#[test]
fn effective_role_takes_the_higher_of_direct_and_inherited_role() {
    use fvoci_model::{ContainerMember, MinimumRole};
    let member = |role, inherited_role| ContainerMember {
        inherited_role,
        ..ContainerMember::new("", "", role)
    };
    assert_eq!(
        super::role_of(&member(ContainerRole::Viewer, None)),
        ContainerRole::Viewer
    );
    assert_eq!(
        super::role_of(&member(ContainerRole::Viewer, Some(MinimumRole::Editor))),
        ContainerRole::Editor
    );
    assert_eq!(
        super::role_of(&member(ContainerRole::Editor, Some(MinimumRole::Viewer))),
        ContainerRole::Editor
    );
    assert_eq!(
        super::role_of(&member(ContainerRole::Admin, Some(MinimumRole::Editor))),
        ContainerRole::Admin
    );
}
