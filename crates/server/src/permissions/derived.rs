//! Derived caller-scoped capability helpers built on top of [`super::grant`],
//! [`super::comment_permission`], and [`super::may_become`].

use fvoci_model::{
    ContainerKind, ContainerKinds, ContainerMember, ContainerPermissions, ContainerRole,
    MinimumRole, OrgKind, WorkspaceRole,
};

use super::{
    Actor, CommentAction, ContainerFacts, ContainerPermission, ContainerScope, Grant,
    WorkspacePermission, allows_in_workspace, comment_permission, grant, may_become,
};

/// Projects `grant` into the wire [`ContainerPermissions`] flags for a container of `kind`.
///
/// Reflects kind-level wall restrictions: diaries are personal-only (refused by `InLinked`
/// and `InShared`), so `can_share` and `can_manage_roles` are always `false` on
/// [`ContainerKind::Diary`].
#[must_use]
pub const fn container_permissions(grant: Grant, kind: ContainerKind) -> ContainerPermissions {
    let mut perms = grant.to_container_permissions();
    if !ContainerKinds::LINKED.holds(kind) {
        perms.can_share = false;
    }
    if !ContainerKinds::SHARED.holds(kind) {
        perms.can_manage_roles = false;
    }
    perms
}

/// What joining an open container would grant `actor` when `grant` permits
/// [`ContainerPermission::Join`], or `None` otherwise.
#[must_use]
pub fn join_offer_for_grant(
    grant: Grant,
    actor: Actor,
    facts: ContainerFacts,
    minimum_role: MinimumRole,
) -> Option<(ContainerRole, ContainerPermissions)> {
    grant
        .allows(ContainerPermission::Join)
        .then(|| join_offer(actor, facts, minimum_role))
        .flatten()
}

/// What joining an open container would grant `actor`: the role joining grants
/// (`minimum_role`) and the resulting [`ContainerPermissions`], or `None` when the caller
/// is already a member (direct or team-inherited) or cannot join (private container,
/// template, diary, guest, or non-member of the workspace).
#[must_use]
pub fn join_offer(
    actor: Actor,
    facts: ContainerFacts,
    minimum_role: MinimumRole,
) -> Option<(ContainerRole, ContainerPermissions)> {
    if facts.scope != ContainerScope::OpenToRead || !actor.works_there() {
        return None;
    }
    if facts.role.is_some() || facts.team_role.is_some() {
        return None;
    }
    let join_role = ContainerRole::from(minimum_role);
    let joined = grant(
        actor,
        ContainerFacts {
            scope: facts.scope,
            role: Some(join_role),
            team_role: facts.team_role,
        },
    );
    Some((join_role, joined.to_container_permissions()))
}

/// Whether a caller holding `grant` as `user_id` may edit a block comment authored by
/// `author_id`, matching [`crate::app::Reached::require_on_comment`].
#[must_use]
pub fn can_edit_comment(grant: Grant, user_id: &str, author_id: &str) -> bool {
    grant.allows(ContainerPermission::CommentCards)
        && grant.allows(comment_permission(
            user_id,
            author_id,
            CommentAction::Change,
        ))
}

/// Whether a caller holding `grant` as `user_id` may delete a block comment authored by
/// `author_id`, matching [`crate::app::Reached::require_on_comment`].
#[must_use]
pub fn can_delete_comment(grant: Grant, user_id: &str, author_id: &str) -> bool {
    grant.allows(ContainerPermission::CommentCards)
        && grant.allows(comment_permission(
            user_id,
            author_id,
            CommentAction::Delete,
        ))
}

/// Whether a caller holding `grant` as `user_id` may edit an inline comment message
/// authored by `author_id`: only the author, while they hold comment permission.
#[must_use]
pub fn can_edit_inline_comment(grant: Grant, user_id: &str, author_id: Option<&str>) -> bool {
    grant.allows(ContainerPermission::CommentCards) && author_id == Some(user_id)
}

/// Whether a caller holding `grant` as `user_id` may delete an inline comment message
/// authored by `author_id`: the author (with comment permission) or a container admin.
#[must_use]
pub fn can_delete_inline_comment(grant: Grant, user_id: &str, author_id: Option<&str>) -> bool {
    grant.allows(ContainerPermission::CommentCards)
        && (author_id == Some(user_id) || grant.allows(ContainerPermission::ManageOthersComments))
}

/// Workspace roles `actor` may assign to a workspace member who currently holds `current`
/// in an organization of `org_kind` with `admin_count` workspace administrators, in
/// display order (`admin`, `member`, `guest`).
///
/// Omits demotion (`member`) for the sole workspace admin (`admin_count <= 1`), matching
/// `setWorkspaceRole`'s `409 last_admin` rule. Empty when the caller does not manage
/// workspace members or in a personal space.
#[must_use]
pub fn assignable_workspace_roles(
    actor: Actor,
    org_kind: OrgKind,
    current: WorkspaceRole,
    admin_count: usize,
) -> Vec<WorkspaceRole> {
    if org_kind == OrgKind::Personal
        || !allows_in_workspace(actor, WorkspacePermission::ManageMembers)
    {
        return Vec::new();
    }
    let sole_admin = current == WorkspaceRole::Admin && admin_count <= 1;
    WorkspaceRole::ALL
        .into_iter()
        .filter(|&to| may_become(current, to) && (!sole_admin || to == WorkspaceRole::Admin))
        .collect()
}

/// The membership with `role` as its direct role.
#[must_use]
pub fn with_role(member: ContainerMember, role: ContainerRole) -> ContainerMember {
    member.with_role(role)
}

/// The effective role a membership grants: the higher of its direct `role` and any
/// `inherited_role`.
#[must_use]
pub fn role_of(member: &ContainerMember) -> ContainerRole {
    member.effective_role()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::table::{GUEST, MEMBER, REMOVED, WORKSPACE_ADMIN};

    #[test]
    fn join_offer_matches_open_non_member_workers_only() {
        let open = |role, team_role| ContainerFacts {
            scope: ContainerScope::OpenToRead,
            role,
            team_role,
        };

        // Regular workspace worker on open container: gets minimum_role and its permissions.
        let (role, perms) = join_offer(MEMBER, open(None, None), MinimumRole::Editor)
            .expect("open container offers join to non-member worker");
        assert_eq!(role, ContainerRole::Editor);
        assert!(perms.can_edit && perms.can_comment && perms.can_manage_properties);
        assert!(!perms.can_manage_roles && !perms.can_delete && !perms.can_manage_visibility);

        let (role, perms) = join_offer(MEMBER, open(None, None), MinimumRole::Commenter)
            .expect("commenter join offer");
        assert_eq!(role, ContainerRole::Commenter);
        assert!(!perms.can_edit && perms.can_comment);

        let (role, perms) =
            join_offer(MEMBER, open(None, None), MinimumRole::Viewer).expect("viewer join offer");
        assert_eq!(role, ContainerRole::Viewer);
        assert!(!perms.can_edit && !perms.can_comment);

        // Workspace admin keeps manager permissions upon joining.
        let (role, perms) = join_offer(WORKSPACE_ADMIN, open(None, None), MinimumRole::Editor)
            .expect("workspace admin join offer");
        assert_eq!(role, ContainerRole::Editor);
        assert!(perms.can_edit && perms.can_manage_roles && perms.can_delete);
        assert!(!perms.can_manage_visibility && !perms.can_share);

        // Already a direct or team-inherited member -> None.
        assert_eq!(
            join_offer(
                MEMBER,
                open(Some(ContainerRole::Viewer), None),
                MinimumRole::Editor
            ),
            None
        );
        assert_eq!(
            join_offer(
                MEMBER,
                open(None, Some(ContainerRole::Viewer)),
                MinimumRole::Editor
            ),
            None
        );

        // Guests, non-members, private containers, templates -> None.
        assert_eq!(
            join_offer(GUEST, open(None, None), MinimumRole::Editor),
            None
        );
        assert_eq!(
            join_offer(REMOVED, open(None, None), MinimumRole::Editor),
            None
        );
        for scope in [
            ContainerScope::InvitedOnly,
            ContainerScope::OpenTemplate,
            ContainerScope::InvitedOnlyTemplate,
            ContainerScope::BuiltIn,
        ] {
            let facts = ContainerFacts {
                scope,
                role: None,
                team_role: None,
            };
            assert_eq!(
                join_offer(MEMBER, facts, MinimumRole::Editor),
                None,
                "{scope:?}"
            );
        }
    }

    #[test]
    fn comment_and_inline_comment_rights_match_handler_rules() {
        let role_grant = |role| {
            grant(
                MEMBER,
                ContainerFacts {
                    scope: ContainerScope::InvitedOnly,
                    role: Some(role),
                    team_role: None,
                },
            )
        };
        let viewer = role_grant(ContainerRole::Viewer);
        let commenter = role_grant(ContainerRole::Commenter);
        let editor = role_grant(ContainerRole::Editor);
        let admin = role_grant(ContainerRole::Admin);

        // Viewer cannot edit or delete even their own historical comment.
        assert!(!can_edit_comment(viewer, "u1", "u1"));
        assert!(!can_delete_comment(viewer, "u1", "u1"));
        assert!(!can_edit_inline_comment(viewer, "u1", Some("u1")));
        assert!(!can_delete_inline_comment(viewer, "u1", Some("u1")));

        // Commenter & editor: own yes, others no.
        for g in [commenter, editor] {
            assert!(can_edit_comment(g, "u1", "u1"));
            assert!(can_delete_comment(g, "u1", "u1"));
            assert!(!can_edit_comment(g, "u1", "u2"));
            assert!(!can_delete_comment(g, "u1", "u2"));
            assert!(can_edit_inline_comment(g, "u1", Some("u1")));
            assert!(can_delete_inline_comment(g, "u1", Some("u1")));
            assert!(!can_edit_inline_comment(g, "u1", Some("u2")));
            assert!(!can_delete_inline_comment(g, "u1", Some("u2")));
        }

        // Container admin: block comments yes/yes for others; inline comments edit=no, delete=yes.
        assert!(can_edit_comment(admin, "u1", "u2"));
        assert!(can_delete_comment(admin, "u1", "u2"));
        assert!(can_edit_inline_comment(admin, "u1", Some("u1")));
        assert!(!can_edit_inline_comment(admin, "u1", Some("u2")));
        assert!(can_delete_inline_comment(admin, "u1", Some("u2")));
        assert!(!can_edit_inline_comment(admin, "u1", None));
        assert!(can_delete_inline_comment(admin, "u1", None));
    }

    #[test]
    fn assignable_workspace_roles_follow_may_become_and_space_kind() {
        use WorkspaceRole::{Admin, Guest, Member};
        assert_eq!(
            assignable_workspace_roles(WORKSPACE_ADMIN, OrgKind::Shared, Admin, 1),
            vec![Admin],
            "sole workspace admin cannot be demoted"
        );
        assert_eq!(
            assignable_workspace_roles(WORKSPACE_ADMIN, OrgKind::Shared, Admin, 2),
            vec![Admin, Member]
        );
        assert_eq!(
            assignable_workspace_roles(WORKSPACE_ADMIN, OrgKind::Shared, Member, 1),
            vec![Admin, Member, Guest]
        );
        assert_eq!(
            assignable_workspace_roles(WORKSPACE_ADMIN, OrgKind::Shared, Guest, 1),
            vec![Guest]
        );
        assert_eq!(
            assignable_workspace_roles(WORKSPACE_ADMIN, OrgKind::Personal, Admin, 1),
            Vec::<WorkspaceRole>::new()
        );
        assert_eq!(
            assignable_workspace_roles(MEMBER, OrgKind::Shared, Member, 2),
            Vec::<WorkspaceRole>::new()
        );
    }

    #[test]
    fn container_permissions_clears_share_and_role_management_on_diaries_only() {
        let admin_grant = grant(
            WORKSPACE_ADMIN,
            ContainerFacts {
                scope: ContainerScope::InvitedOnly,
                role: Some(ContainerRole::Admin),
                team_role: None,
            },
        );
        let diary = container_permissions(admin_grant, ContainerKind::Diary);
        assert!(diary.can_edit && diary.can_delete && diary.can_manage_properties);
        assert!(!diary.can_share, "diaries cannot be publicly shared");
        assert!(!diary.can_manage_roles, "diaries have no shared members");

        for kind in [
            ContainerKind::Board,
            ContainerKind::Wiki,
            ContainerKind::Course,
            ContainerKind::Trip,
            ContainerKind::Journal,
        ] {
            let perms = container_permissions(admin_grant, kind);
            assert!(perms.can_share, "{kind:?} can be shared");
            assert!(perms.can_manage_roles, "{kind:?} can manage roles");
        }
    }
}
