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

/// Effective public-link policy for a container after combining server and organization settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicLinksPolicy {
    /// Both the server and organization allow public links for eligible container kinds.
    Allowed,
    /// Either the server or the organization has public links turned off.
    Disabled,
}

impl PublicLinksPolicy {
    /// Returns whether public links are permitted under this policy.
    #[must_use]
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// Projects `grant` into the wire [`ContainerPermissions`] flags for a container of `kind`
/// under `public_links` (the combined server `allow_public_links` and organization
/// `public_links` policy).
///
/// Reflects kind-level wall restrictions: diaries are personal-only (refused by `InLinked`
/// and `InShared`), so `can_share`, `can_manage_roles`, and `can_manage_visibility` are
/// always `false` on [`ContainerKind::Diary`].
#[must_use]
pub const fn container_permissions(
    grant: Grant,
    kind: ContainerKind,
    public_links: PublicLinksPolicy,
) -> ContainerPermissions {
    let mut perms = grant.to_container_permissions();
    if !public_links.is_allowed() || !ContainerKinds::LINKED.holds(kind) {
        perms.can_share = false;
    }
    if !ContainerKinds::SHARED.holds(kind) {
        perms.can_manage_roles = false;
        perms.can_manage_visibility = false;
    }
    perms
}

/// What joining an open container of `kind` would grant `actor` when `grant` permits
/// [`ContainerPermission::Join`], or `None` otherwise.
#[must_use]
pub fn join_offer_for_grant(
    grant: Grant,
    actor: Actor,
    facts: ContainerFacts,
    kind: ContainerKind,
    minimum_role: MinimumRole,
    public_links: PublicLinksPolicy,
) -> Option<(ContainerRole, ContainerPermissions)> {
    grant
        .allows(ContainerPermission::Join)
        .then(|| join_offer(actor, facts, kind, minimum_role, public_links))
        .flatten()
}

/// What joining an open container of `kind` would grant `actor`: the role joining grants
/// (`minimum_role`) and the resulting [`ContainerPermissions`], or `None` when the caller
/// already holds an effective role at or above `minimum_role`, or cannot join (private
/// container, template, diary, guest, or non-member of the workspace).
#[must_use]
pub fn join_offer(
    actor: Actor,
    facts: ContainerFacts,
    kind: ContainerKind,
    minimum_role: MinimumRole,
    public_links: PublicLinksPolicy,
) -> Option<(ContainerRole, ContainerPermissions)> {
    if facts.scope != ContainerScope::OpenToRead
        || !ContainerKinds::OPEN_TO_READ.holds(kind)
        || !actor.works_there()
    {
        return None;
    }
    let join_role = ContainerRole::from(minimum_role);
    let effective_role = facts
        .role
        .max(facts.team_role.map(|role| role.min(ContainerRole::Editor)));
    if effective_role.is_some_and(|role| role >= join_role) {
        return None;
    }
    let joined = grant(
        actor,
        ContainerFacts {
            scope: facts.scope,
            role: Some(join_role),
            team_role: facts.team_role,
        },
    );
    Some((join_role, container_permissions(joined, kind, public_links)))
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
    fn join_offer_matches_open_workers_and_role_upgrades() {
        let open = |role, team_role| ContainerFacts {
            scope: ContainerScope::OpenToRead,
            role,
            team_role,
        };
        let offer = |actor, facts, min_role| {
            join_offer(
                actor,
                facts,
                ContainerKind::Board,
                min_role,
                PublicLinksPolicy::Allowed,
            )
        };

        // Regular workspace worker on open container: gets minimum_role and its permissions.
        let (role, perms) = offer(MEMBER, open(None, None), MinimumRole::Editor)
            .expect("open container offers join to non-member worker");
        assert_eq!(role, ContainerRole::Editor);
        assert!(perms.can_edit && perms.can_comment && perms.can_manage_properties);
        assert!(!perms.can_manage_roles && !perms.can_delete && !perms.can_manage_visibility);

        let (role, perms) =
            offer(MEMBER, open(None, None), MinimumRole::Commenter).expect("commenter join offer");
        assert_eq!(role, ContainerRole::Commenter);
        assert!(!perms.can_edit && perms.can_comment);

        let (role, perms) =
            offer(MEMBER, open(None, None), MinimumRole::Viewer).expect("viewer join offer");
        assert_eq!(role, ContainerRole::Viewer);
        assert!(!perms.can_edit && !perms.can_comment);

        // Workspace admin keeps manager permissions upon joining.
        let (role, perms) = offer(WORKSPACE_ADMIN, open(None, None), MinimumRole::Editor)
            .expect("workspace admin join offer");
        assert_eq!(role, ContainerRole::Editor);
        assert!(perms.can_edit && perms.can_manage_roles && perms.can_delete);
        assert!(!perms.can_manage_visibility && !perms.can_share);

        // Direct or team-inherited viewer/commenter below minimum_role receives upgrade offer.
        for facts in [
            open(Some(ContainerRole::Viewer), None),
            open(None, Some(ContainerRole::Viewer)),
            open(Some(ContainerRole::Commenter), None),
            open(None, Some(ContainerRole::Commenter)),
        ] {
            let (role, perms) = offer(MEMBER, facts, MinimumRole::Editor)
                .expect("lower effective role receives upgrade join offer");
            assert_eq!(role, ContainerRole::Editor);
            assert!(perms.can_edit && perms.can_comment && perms.can_manage_properties);
        }

        // Already at or above minimum_role (directly or via team) -> None.
        for (facts, min_role) in [
            (open(Some(ContainerRole::Editor), None), MinimumRole::Editor),
            (open(None, Some(ContainerRole::Editor)), MinimumRole::Editor),
            (
                open(Some(ContainerRole::Viewer), Some(ContainerRole::Editor)),
                MinimumRole::Editor,
            ),
            (open(None, Some(ContainerRole::Viewer)), MinimumRole::Viewer),
            (open(Some(ContainerRole::Admin), None), MinimumRole::Editor),
        ] {
            assert_eq!(
                offer(MEMBER, facts, min_role),
                None,
                "{facts:?} {min_role:?}"
            );
        }

        // Diaries never offer open-container join even if passed OpenToRead directly.
        assert_eq!(
            join_offer(
                MEMBER,
                open(None, None),
                ContainerKind::Diary,
                MinimumRole::Editor,
                PublicLinksPolicy::Allowed,
            ),
            None
        );

        // Guests, non-members, private containers, templates -> None.
        assert_eq!(offer(GUEST, open(None, None), MinimumRole::Editor), None);
        assert_eq!(offer(REMOVED, open(None, None), MinimumRole::Editor), None);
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
            assert_eq!(offer(MEMBER, facts, MinimumRole::Editor), None, "{scope:?}");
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
    fn container_permissions_respects_diary_wall_and_public_links_policy() {
        let admin_grant = grant(
            WORKSPACE_ADMIN,
            ContainerFacts {
                scope: ContainerScope::InvitedOnly,
                role: Some(ContainerRole::Admin),
                team_role: None,
            },
        );
        let diary = container_permissions(
            admin_grant,
            ContainerKind::Diary,
            PublicLinksPolicy::Allowed,
        );
        assert!(diary.can_edit && diary.can_delete && diary.can_manage_properties);
        assert!(!diary.can_share, "diaries cannot be publicly shared");
        assert!(!diary.can_manage_roles, "diaries have no shared members");
        assert!(
            !diary.can_manage_visibility,
            "diaries stay private and cannot change visibility"
        );

        for kind in [
            ContainerKind::Board,
            ContainerKind::Wiki,
            ContainerKind::Course,
            ContainerKind::Trip,
            ContainerKind::Journal,
        ] {
            let allowed = container_permissions(admin_grant, kind, PublicLinksPolicy::Allowed);
            assert!(allowed.can_share, "{kind:?} can be shared when enabled");
            assert!(allowed.can_manage_roles, "{kind:?} can manage roles");
            assert!(
                allowed.can_manage_visibility,
                "{kind:?} can manage visibility"
            );

            let blocked = container_permissions(admin_grant, kind, PublicLinksPolicy::Disabled);
            assert!(
                !blocked.can_share,
                "{kind:?} canShare is false when public links are disabled"
            );
            assert!(blocked.can_manage_roles, "{kind:?} keeps role management");
            assert!(
                blocked.can_manage_visibility,
                "{kind:?} keeps visibility management"
            );
        }
    }
}
