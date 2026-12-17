//! The boards that exist, board membership and board templates.
//!
//! Deleting a board moves it to the trash and restoring brings it back; both are in
//! [`crate::trash`]. Memberships are kept in a table of their own and go with their
//! board.

use fvoci_model::{
    CardPropertyDefinition, Container, ContainerKinds, ContainerMember, ContainerVisibility,
    MinimumRole, PublicContainers,
};

use crate::Store;
// Re-exported through `containers` so newer modules avoid naming the legacy table module.
pub(crate) use crate::container_team_access::inherited_members_source;
use crate::db::{FromRow, Id, Row, Scope, Sql};
use crate::error::StoreError;
use crate::{container_kinds, members};

mod membership;
mod write;

pub use crate::container_membership::{MemberAdded, MemberUpdated};
pub use crate::container_team_access::{ContainerAccessFacts, RefResolutionChunk};
pub(crate) use membership::{
    delete_member, fetch_members, find_member, get_members_for_container, role_from_text,
    save_member, select_members,
};
pub(crate) use write::{
    hold_container, insert_container, insert_container_row, insert_container_with_admin,
    lock_container, lock_container_for_deletion, lock_container_of_kind, lock_containers,
    lock_containers_for_deletion,
};

/// The order of a list of boards read through the alias `b`: by when they were made,
/// and by identifier where that is the same.
pub(crate) const OLDEST_CONTAINER_FIRST: &str = " ORDER BY b.created_at, b.id";

/// The name of every board column, in the order rows are read and written.
pub(crate) const CONTAINER_COLUMNS: &str = "id, workspace_id, created_by, modified_by, \
     visibility, minimum_role, title, description, icon, show_description, is_template, \
     is_builtin, template_version, properties, card_properties, created_at, updated_at, kind, \
     due_date_property_id, done_when, card_id_prefix";

/// Select list of every board column qualified with alias `b.`.
pub(crate) const CONTAINER_SELECT_B: &str = "b.id, b.workspace_id, b.created_by, b.modified_by, \
     b.visibility, b.minimum_role, b.title, b.description, b.icon, b.show_description, \
     b.is_template, b.is_builtin, b.template_version, b.properties, b.card_properties, \
     b.created_at, b.updated_at, b.kind, b.due_date_property_id, b.done_when, b.card_id_prefix";

/// Number of columns in [`CONTAINER_COLUMNS`] and [`CONTAINER_SELECT_B`].
pub(crate) const CONTAINER_COLUMN_COUNT: usize = 21;

/// What joining a board did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Joined {
    /// The user was no member and is one now, with the board's minimum role.
    New(ContainerMember),
    /// The user was a member below the board's minimum role and has that role now.
    Raised(ContainerMember),
    /// The user was a member with the minimum role or a higher one; nothing changed.
    Already(ContainerMember),
}

impl Joined {
    /// The membership as it is after joining.
    #[cfg(any(test, feature = "test-util"))]
    pub fn into_member(self) -> ContainerMember {
        match self {
            Self::New(member) | Self::Raised(member) | Self::Already(member) => member,
        }
    }
}

/// What became of a change to a membership that must leave its board an administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberChange {
    /// The change was made.
    Done,
    /// The user is no member of the board; nothing changed.
    NotAMember,
    /// The user is the board's only administrator and the change would have ended
    /// that; nothing changed.
    LastAdmin,
}

impl Store {
    /// Returns the board with the given identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board, and
    /// [`StoreError::Corrupt`] if its stored type or minimum role is not a known one.
    pub async fn get_container(&self, container_id: &str) -> Result<Container, StoreError> {
        self.with_conn(async |scope| get_container(scope, container_id).await)
            .await
    }

    /// Returns the boards of `kinds` of a workspace that a user is a member of and, with
    /// [`PublicContainers::Include`], the open ones of the workspace (with
    /// [`PublicContainers::OpenToRead`], its open wikis and courses), oldest first.
    /// Templates are left out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_containers_for_user_and_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
        public_containers: PublicContainers,
        kinds: ContainerKinds,
    ) -> Result<Vec<Container>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = select_containers_of_user(scope, user_id, public_containers, kinds);
            sql.push_bind(" AND b.workspace_id = ", Id(workspace_id))
                .push(OLDEST_CONTAINER_FIRST);
            fetch_containers(scope, sql).await
        })
        .await
    }

    /// Returns the boards of a workspace with the given identifiers, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotAllFound`] unless exactly one board is found per identifier.
    pub async fn get_containers_in_workspace_by_ids(
        &self,
        container_ids: &[String],
        workspace_id: &str,
    ) -> Result<Vec<Container>, StoreError> {
        let ids = container_ids;
        self.with_conn(async |scope| {
            get_containers_in_workspace_by_ids(scope, ids, workspace_id).await
        })
        .await
    }

    /// Returns the templates of a workspace that are open or that the user is a member of,
    /// oldest first. The built-in templates are not among them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_template_boards(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Vec<Container>, StoreError> {
        self.with_conn(async |scope| {
            crate::workspaces::get_template_boards(scope, workspace_id, user_id).await
        })
        .await
    }

    /// Returns the templates the server ships with, oldest first. They are the system
    /// organization's, in its workspace: every organization is offered them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_builtin_templates(&self) -> Result<Vec<Container>, StoreError> {
        self.with_conn(get_builtin_templates).await
    }

    /// Removes the built-in templates together with their blocks, for good: they do not
    /// go to the trash. For tests: it neither takes the lock of
    /// [`Store::replace_builtin_templates`] nor hands back the templates' files, so the
    /// server replaces its templates with that.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is removed then.
    pub async fn remove_builtin_templates(&self) -> Result<(), StoreError> {
        self.transaction(remove_builtin_templates).await
    }
}

/// Starts `SELECT <board columns> FROM containers`.
fn select_containers(scope: &Scope<'_>) -> Sql {
    scope.sql(["SELECT ", CONTAINER_COLUMNS, " FROM containers"])
}

pub(crate) async fn fetch_containers(
    scope: &mut Scope<'_>,
    sql: Sql,
) -> Result<Vec<Container>, StoreError> {
    scope.all(sql).await
}

impl FromRow for Container {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        container_from_row_at(row, 0)
    }
}

pub(crate) fn container_from_row_at(row: &Row, base: usize) -> Result<Container, StoreError> {
    Ok(Container {
        id: row.id(base)?,
        workspace_id: row.id(base + 1)?,
        created_by: row.id(base + 2)?,
        modified_by: row.id(base + 3)?,
        visibility: visibility_from_text(&row.text(base + 4)?)?,
        kind: container_kinds::kind_from_text(&row.text(base + 17)?)?,
        minimum_role: minimum_role_from_text(&row.text(base + 5)?)?,
        title: row.text(base + 6)?,
        description: row.text(base + 7)?,
        icon: row.text(base + 8)?,
        show_description: row.bool(base + 9)?,
        is_template: row.bool(base + 10)?,
        is_builtin: row.bool(base + 11)?,
        template_version: row.int(base + 12)?,
        properties: row.json_map(base + 13, "properties")?,
        card_properties: card_properties_from_row(row, base + 14)?,
        due_date_property_id: row.opt_text(base + 18)?.filter(|id| !id.is_empty()),
        done_when: row.opt_json_as(base + 19, "done_when")?,
        card_id_prefix: row.opt_text(base + 20)?.filter(|s| !s.is_empty()),
        created_at: row.time(base + 15)?,
        updated_at: row.time(base + 16)?,
        // A board that exists is not deleted.
        deleted_at: None,
    })
}

fn visibility_from_text(text: &str) -> Result<ContainerVisibility, StoreError> {
    text.parse().map_err(|_| StoreError::Corrupt {
        column: "visibility",
        reason: format!("unknown board visibility {text:?}"),
    })
}

fn minimum_role_from_text(text: &str) -> Result<MinimumRole, StoreError> {
    MinimumRole::ALL
        .into_iter()
        .find(|role| role.as_str() == text)
        .ok_or_else(|| StoreError::Corrupt {
            column: "minimum_role",
            reason: format!("unknown minimum role {text:?}"),
        })
}

/// Reads the card property definitions of a board. JSON `null` reads as no definitions.
pub(crate) fn card_properties_from_row(
    row: &Row,
    index: usize,
) -> Result<Vec<CardPropertyDefinition>, StoreError> {
    Ok(row
        .opt_json_as(index, "card_properties")?
        .unwrap_or_default())
}

pub(crate) async fn find_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Option<Container>, StoreError> {
    let mut sql = select_containers(scope);
    sql.push_bind(" WHERE id = ", Id(container_id));
    Ok(fetch_containers(scope, sql).await?.into_iter().next())
}

pub(crate) async fn get_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Container, StoreError> {
    find_container(scope, container_id)
        .await?
        .ok_or_else(|| StoreError::not_found("boards"))
}

/// Starts the query for the boards of `kinds` a user can reach: `SELECT DISTINCT` over
/// boards joined with the user's own membership (`bm`, none or one), without templates,
/// narrowed to the user's boards and, if asked for, the open ones where the user works.
/// A membership counts while the user is a member of the board's workspace, and if it
/// has a role. More `AND` conditions on `b` may follow.
///
/// The join takes the user's membership alone: joined with every membership of each
/// board, the rows of the others were read and sorted only for `DISTINCT` to drop them
/// (a workspace of 1,905 boards and 118,499 memberships: 41 ms, 3 ms without).
pub(crate) fn select_containers_of_user(
    scope: &Scope<'_>,
    user_id: &str,
    public_containers: PublicContainers,
    kinds: ContainerKinds,
) -> Sql {
    let mut sql = scope.sql([
        "SELECT DISTINCT ",
        CONTAINER_SELECT_B,
        " FROM containers AS b LEFT JOIN container_members AS bm ON b.id = bm.container_id \
         AND bm.user_id = ",
    ]);
    sql.bind(Id(user_id)).push(" WHERE b.is_template = false");
    container_kinds::push_kinds(&mut sql, "b.kind", kinds);
    match public_containers {
        PublicContainers::Include => {
            members::push_open_containers_at_work(&mut sql, user_id, ContainerKinds::EVERY)
        }
        PublicContainers::OpenToRead => {
            members::push_open_containers_at_work(&mut sql, user_id, ContainerKinds::OPEN_TO_READ)
        }
        PublicContainers::Exclude => sql.push(" AND ("),
    };
    sql.push("(");
    members::push_own_membership_in_workspace(&mut sql, user_id).push(") OR ");
    crate::container_team_access::push_has_team_role(&mut sql, scope, user_id);
    sql.push(")");
    sql
}

pub(crate) async fn get_containers_in_workspace_by_ids(
    scope: &mut Scope<'_>,
    container_ids: &[String],
    workspace_id: &str,
) -> Result<Vec<Container>, StoreError> {
    let mut sql = select_containers(scope);
    sql.push_bind(" WHERE workspace_id = ", Id(workspace_id))
        .push(" AND id IN (")
        .bind_list(container_ids.iter().map(|id| Id(id)))
        .push(") ORDER BY created_at, id");
    let containers = fetch_containers(scope, sql).await?;
    if containers.len() == container_ids.len() {
        Ok(containers)
    } else {
        tracing::warn!(
            found = containers.len(),
            asked = container_ids.len(),
            "get_containers_in_workspace_by_ids: mismatched number of boards found"
        );
        Err(StoreError::NotAllFound {
            entity: "board",
            ids: container_ids.to_vec(),
        })
    }
}

pub(crate) async fn get_builtin_templates(
    scope: &mut Scope<'_>,
) -> Result<Vec<Container>, StoreError> {
    let mut sql = select_containers(scope);
    sql.push_bind(" WHERE is_builtin = ", true)
        .push(" ORDER BY created_at, id");
    fetch_containers(scope, sql).await
}

pub(crate) async fn remove_builtin_templates(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    // The built-in templates are removed for good, past the trash.
    let mut sql = scope.sql(
        "DELETE FROM blocks WHERE container_id IN (SELECT id FROM containers WHERE is_builtin = ",
    );
    sql.bind(true).push(")");
    scope.execute(sql).await?;
    let mut sql = scope.sql("DELETE FROM containers WHERE is_builtin = ");
    sql.bind(true);
    let count = scope.execute(sql).await?;
    tracing::debug!(count, "removed the built-in templates");
    Ok(())
}

#[cfg(test)]
mod tests;
