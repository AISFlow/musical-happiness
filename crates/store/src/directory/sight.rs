//! What a user is in an organization and by which provider they come to it, which workspaces
//! and organizations they are in, which other users they see, and who of them writes in a
//! place.

use fvoci_model::{
    ContainerKind, ContainerKinds, ContainerVisibility, OrgKind, OrgRole, User, UserOrganization,
    UserWorkspace, WorkspaceRole,
};

use super::{IN_USE, Making, SessionTaken, every_organization, memberships_of};
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;
use crate::{body_versions, container_team_access, users, users_by_id};

/// What a user is in a workspace, and whose the workspace is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceAccess {
    /// The organization the workspace belongs to.
    pub org_id: String,
    /// What the user is in that organization; `None` for somebody who is in the
    /// workspace without belonging to the organization, and for a user's own space
    /// (agreeing with [`Store::org_role_of_user`]).
    pub org_role: Option<OrgRole>,
    /// What the user is in the workspace.
    pub workspace_role: WorkspaceRole,
    /// Which sessions of the user open the workspace.
    pub takes: SessionTaken,
    /// What the organization is: one that people work in together, or the user's own
    /// space.
    pub kind: OrgKind,
}

impl WorkspaceAccess {
    /// Whether the user works in the workspace: a member of it who is no guest. A
    /// guest is on the boards they were invited to and reaches those by their board;
    /// what a member may do in the workspace (see its open boards, make a board, join
    /// one) a guest may not.
    #[must_use]
    pub fn works_there(&self) -> bool {
        self.workspace_role != WorkspaceRole::Guest
    }
}

/// Whom a user sees of the other users in a workspace the user is a member of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The workspace's members, and who is on a board of it with the user: what whoever
    /// works in the workspace sees.
    Workspace,
    /// Who is on a board of the workspace with the user: what a guest sees.
    SharedContainers,
}

/// What a user looks at other users for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looking {
    /// Among the people: a list, a search, the candidates of a mention. Only who is in
    /// the workspace now.
    AmongPeople,
    /// By name: the users named by their identifiers, to show who wrote what. Who left
    /// the workspace too, where they wrote on a board the seer reads.
    ByName,
}

/// The users one user sees: in one workspace, as far as [`Reach`] goes, or across every
/// workspace they are in; and for what ([`Looking`]). The user sees themselves. The
/// rule is the server's `permissions::sees_person`; this is its form in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight<'a> {
    /// In the workspace, which the seer is a member of (the caller has asked).
    InWorkspace {
        /// The user who looks.
        seer_id: &'a str,
        /// The workspace the seer looks in.
        workspace_id: &'a str,
        /// How far the seer sees in it.
        reach: Reach,
        /// What for.
        looking: Looking,
    },
    /// Anywhere, by name: who shares with the seer a workspace the seer works in (is no
    /// guest of), or a board of a workspace both are members of, or wrote on a board
    /// the seer reads.
    Anywhere {
        /// The user who looks.
        seer_id: &'a str,
    },
}

/// Pushes the condition that the user `id` is one `sight` sees.
pub(crate) fn push_seen(sql: &mut Sql, scope: &Scope<'_>, sight: Sight<'_>) {
    match sight {
        Sight::InWorkspace {
            seer_id,
            workspace_id,
            reach,
            looking,
        } => {
            // The seer is a member of the workspace, which the store asks too.
            sql.push(
                " AND EXISTS (SELECT 1 FROM workspace_members AS seer WHERE seer.workspace_id = ",
            )
            .bind(Id(workspace_id))
            .push_bind(" AND seer.user_id = ", Id(seer_id))
            .push_bind(") AND (id = ", Id(seer_id));
            match reach {
                // Every member of the workspace. Who is on a board of it with the seer
                // and in it still is one of them: their boards' people are not read
                // again, which made the planner walk every membership of the
                // organization (a people list of 118,499 memberships: 471 ms, 7 ms
                // without).
                Reach::Workspace => {
                    sql.push(" OR id IN (SELECT wm.user_id FROM workspace_members AS wm WHERE wm.workspace_id = ")
                        .bind(Id(workspace_id))
                        .push(")");
                }
                // On a board of the workspace with the seer, and in the workspace still.
                Reach::SharedContainers => {
                    sql.push(
                        " OR id IN (SELECT other.user_id FROM container_members AS mine \
                         JOIN containers AS b ON b.id = mine.container_id \
                         JOIN ",
                    )
                    .push(&container_team_access::directory_members(scope))
                    .push(
                        " AS other ON other.container_id = mine.container_id \
                         JOIN workspace_members AS them \
                         ON them.workspace_id = b.workspace_id AND them.user_id = other.user_id \
                         WHERE mine.user_id = ",
                    )
                    .bind(Id(seer_id))
                    .push_bind(" AND b.workspace_id = ", Id(workspace_id))
                    .push(&scope.same_organization(&[("mine", "b"), ("other", "b"), ("them", "b")]))
                    .push(")");
                }
            }
            if looking == Looking::ByName {
                push_writer(sql, scope, seer_id, Some((workspace_id, reach)));
            }
            sql.push(")");
        }
        Sight::Anywhere { seer_id } => {
            sql.push_bind(" AND (id = ", Id(seer_id))
                .push(
                    " OR id IN (SELECT them.user_id FROM workspace_members AS me \
                     JOIN workspace_members AS them ON them.workspace_id = me.workspace_id \
                     JOIN workspaces AS t ON t.id = me.workspace_id \
                     JOIN organizations AS o ON o.id = t.org_id WHERE me.user_id = ",
                )
                .bind(Id(seer_id))
                .push_bind(" AND me.role <> ", WorkspaceRole::Guest.as_str())
                .push(IN_USE)
                .push(&scope.same_organization(&[("me", "t"), ("them", "t")]))
                .push(
                    ") OR id IN (SELECT other.user_id FROM container_members AS mine \
                     JOIN containers AS b ON b.id = mine.container_id \
                     JOIN workspace_members AS me \
                     ON me.workspace_id = b.workspace_id AND me.user_id = mine.user_id \
                     JOIN workspaces AS t ON t.id = b.workspace_id \
                     JOIN organizations AS o ON o.id = t.org_id \
                     JOIN ",
                )
                .push(&container_team_access::directory_members(scope))
                .push(
                    " AS other ON other.container_id = mine.container_id \
                     JOIN workspace_members AS them \
                     ON them.workspace_id = b.workspace_id AND them.user_id = other.user_id \
                     WHERE mine.user_id = ",
                )
                .bind(Id(seer_id))
                .push(IN_USE)
                .push(&scope.same_organization(&[
                    ("mine", "b"),
                    ("b", "t"),
                    ("me", "t"),
                    ("other", "b"),
                    ("them", "b"),
                ]))
                .push(")");
            push_writer(sql, scope, seer_id, None);
            sql.push(")");
        }
    }
}

/// Pushes `OR` the condition that the user `id` authored a board, a block, a kept
/// comment version, a kept version of a card's body or a version of a file the seer
/// reads, as
/// `permissions::grant` has it: one they hold a
/// role on, or an open template or an open wiki of a workspace they work in; of the
/// workspace `within`
/// names, as far as its [`Reach`] goes, or of any workspace in use the seer is a member
/// of.
fn push_writer(sql: &mut Sql, scope: &Scope<'_>, seer_id: &str, within: Option<(&str, Reach)>) {
    sql.push(
        " OR EXISTS (SELECT 1 FROM containers AS b \
         JOIN workspace_members AS me ON me.workspace_id = b.workspace_id \
         JOIN workspaces AS t ON t.id = b.workspace_id \
         JOIN organizations AS o ON o.id = t.org_id \
         WHERE me.user_id = ",
    )
    .bind(Id(seer_id))
    .push(IN_USE)
    .push(&scope.same_organization(&[("b", "t"), ("me", "t")]))
    .push(" AND (b.created_by = users.id")
    .push(&crate::file_versions::or_wrote_file_of_container(scope))
    .push(" OR EXISTS (SELECT 1 FROM blocks bl WHERE bl.container_id = b.id")
    .push(&scope.same_organization(&[("bl", "b")]))
    .push(
        " AND (bl.created_by = users.id OR bl.modified_by = users.id \
         OR (bl.type = 'comment' AND EXISTS (SELECT 1 FROM comment_versions cv \
         WHERE cv.block_id = bl.id AND cv.written_by = users.id",
    )
    .push(&scope.same_organization(&[("cv", "bl")]))
    .push(")) OR (")
    .push(&body_versions::with_room_sql("bl.type"))
    .push(
        " AND EXISTS (SELECT 1 FROM body_version_editors ve \
         WHERE ve.block_id = bl.id AND ve.version > 0 AND ve.user_id = users.id",
    )
    .push(&scope.same_organization(&[("ve", "bl")]))
    .push(
        ")))) OR EXISTS (SELECT 1 FROM deleted_blocks d \
         JOIN comment_versions cv ON cv.block_id = d.id \
         WHERE d.container_id = b.id AND cv.written_by = users.id",
    )
    .push(&scope.same_organization(&[("d", "b"), ("cv", "d")]))
    .push(" AND ")
    .push(&scope.json_text("d.block", "type"))
    .push(" = 'comment'))");
    let open_where_seer_works = match within {
        Some((workspace_id, reach)) => {
            sql.push_bind(" AND b.workspace_id = ", Id(workspace_id));
            reach == Reach::Workspace
        }
        None => true,
    };
    sql.push(
        " AND (EXISTS (SELECT 1 FROM container_members AS mine WHERE mine.container_id = b.id \
         AND mine.user_id = me.user_id",
    )
    .push(&scope.same_organization(&[("mine", "b")]))
    .push(")");
    sql.push(" OR ");
    container_team_access::push_has_team_role(sql, scope, seer_id);
    if open_where_seer_works {
        // Read without a role: an open template, an open wiki, and an open course, for
        // who works in its workspace. An open board that is none of these is joined to be
        // read.
        sql.push_bind(" OR (b.visibility = ", ContainerVisibility::Open.as_str())
            .push_bind(" AND (b.is_template = ", true)
            .push(" OR b.kind IN (")
            .bind_list(
                ContainerKinds::OPEN_TO_READ
                    .iter()
                    .map(ContainerKind::as_str),
            )
            .push_bind(")) AND me.role <> ", WorkspaceRole::Guest.as_str())
            .push(")");
    }
    sql.push("))");
}

impl Store {
    /// The users `sight` takes in whose login name, display name or a part of whose
    /// name (either way round, and the name they wrote) contains `search_query`,
    /// ignoring case: at most ten, the oldest accounts first; for an empty query the ten
    /// oldest of them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    #[expect(clippy::disallowed_methods, reason = "searches visible org users")]
    pub async fn search_users_in_sight(
        &self,
        sight: Sight<'_>,
        search_query: &str,
    ) -> Result<Vec<User>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                users::search_users(scope, search_query, |sql, scope| {
                    push_seen(sql, scope, sight);
                })
                .await
            })
            .await
    }

    /// The users with the given identifiers that `sight` takes in, oldest first, each
    /// once. A user it does not take in is left out, as one that does not exist: the
    /// answer does not say which identifiers found nobody, nor why.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "looks up visible org users")]
    pub async fn get_users_in_sight(
        &self,
        sight: Sight<'_>,
        user_ids: &[String],
    ) -> Result<Vec<User>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                users_by_id::found_users_by_ids(scope, user_ids, |sql, scope| {
                    push_seen(sql, scope, sight);
                })
                .await
            })
            .await
    }

    /// The workspaces the user is a member of, in every organization: by organization,
    /// the oldest first, and in each the oldest workspace first; the workspace of the
    /// user's own space last, whenever it was made. `making` is that of the asking
    /// session: a workspace of an organization that takes only sessions made through
    /// another provider says so (`sso_required`), and the user's own space says that
    /// it takes a session that has shown the password (`password_required`); both are
    /// listed all the same.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a stored role is none.
    #[expect(clippy::disallowed_methods, reason = "lists user workspaces")]
    pub async fn workspaces_of_user(
        &self,
        user_id: &str,
        making: Making<&str>,
    ) -> Result<Vec<UserWorkspace>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let memberships = memberships_of(scope, user_id).await?;
                Ok(memberships
                    .into_iter()
                    .map(|membership| membership.listed_for(making))
                    .collect())
            })
            .await
    }

    /// The provider a session of the user must be made through to open what is the
    /// organization's: `Some` if the organization takes no other session and the user
    /// has a place in it, as a member of it or of one of its workspaces in use. `None`
    /// for an organization that takes a password too or is not in use, and for a user
    /// who has no place in it, whether it exists or not: who has nothing there to open
    /// is told nothing of it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "resolves required OIDC provider")]
    pub async fn required_provider_for(
        &self,
        user_id: &str,
        org_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |s| {
                every_organization::required_provider_for(s, user_id, org_id).await
            })
            .await
    }

    /// What the user is in the organization; `None` for somebody who is no member, and
    /// for an organization that is not in use or is the system's, whether it exists or
    /// not. And for a user's own space, its owner's too: nobody is anything in it to
    /// the operations of an organization, which ask here who administers one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if the stored role is none.
    #[expect(clippy::disallowed_methods, reason = "resolves user role in named org")]
    pub async fn org_role_of_user(
        &self,
        user_id: &str,
        org_id: &str,
    ) -> Result<Option<OrgRole>, StoreError> {
        self.system()
            .with_conn(async |s| every_organization::org_role_of_user(s, user_id, org_id).await)
            .await
    }

    /// Every organization in use that people work in together of which `user_id` is a
    /// member, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "lists organizations of caller")]
    pub async fn organizations_of_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<UserOrganization>, StoreError> {
        self.system()
            .with_conn(async |s| every_organization::organizations_of_user(s, user_id).await)
            .await
    }
}
