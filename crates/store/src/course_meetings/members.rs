//! Who a course's meetings are for: the course in use, and its active members.

use std::collections::HashMap;

use fvoci_model::ContainerKind;

use crate::containers::inherited_members_source;
use crate::db::{Id, Ids, LockRank, Param, RowLock, Scope, Sql};
use crate::error::StoreError;

/// Verifies `course_id` is a live `ContainerKind::Course` in a live workspace and
/// organization matching `org`, returning its `workspace_id`.
pub(crate) async fn require_live_course(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: Param,
) -> Result<String, StoreError> {
    let mut sql = scope.sql(
        "SELECT c.workspace_id \
         FROM containers AS c \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE c.id = ",
    );
    sql.bind(Id(course_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("c", "w")]));
    sql.push_lock(scope.row_lock(LockRank::Container, course_id, RowLock::KeyShare.of("c")));
    scope.one(sql, "course").await
}

/// The course whose members a statement asks for, and its organization: where the two
/// come from.
#[derive(Debug, Clone)]
enum Course<'a> {
    /// One course, by values the statement binds.
    Named { course_id: &'a str, org: Param },
    /// The course of each row of the relation the statement calls `claimed`, by its
    /// columns `course_id` and `org_id`: the subquery is joined to it `LATERAL`.
    OfEachClaimed,
}

impl Course<'_> {
    /// Appends `text` and then the course's identifier.
    fn push_id(&self, sql: &mut Sql, text: &'static str) {
        match self {
            Self::Named { course_id, .. } => sql.push_bind(text, Id(course_id)),
            Self::OfEachClaimed => sql.push([text, "claimed.course_id"]),
        };
    }

    /// Appends `text` and then the identifier of the course's organization.
    fn push_org(&self, sql: &mut Sql, text: &'static str) {
        match self {
            Self::Named { org, .. } => sql.push_bind(text, org.clone()),
            Self::OfEachClaimed => sql.push([text, "claimed.org_id"]),
        };
    }
}

/// Appends the SQL subquery producing active enrolled `user_id` rows for live course
/// `course_id` in organization `org` (both direct `container_members` and inherited group
/// members who are active workspace members and not deleted/erased).
pub(crate) fn push_active_course_members_subquery(
    scope: &Scope<'_>,
    sql: &mut Sql,
    course_id: &str,
    org: Param,
) {
    push_members_of(scope, sql, &Course::Named { course_id, org });
}

/// Appends the subquery of the active enrolled members of `course`, one `user_id` a row.
fn push_members_of(scope: &Scope<'_>, sql: &mut Sql, course: &Course<'_>) {
    let inherited = inherited_members_source(scope);
    let course_kind = ContainerKind::Course.as_str();
    sql.push(
        "(SELECT cm.user_id \
          FROM container_members AS cm \
          JOIN containers AS c ON c.id = cm.container_id \
          JOIN workspace_members AS wm \
            ON wm.workspace_id = c.workspace_id AND wm.user_id = cm.user_id \
          JOIN workspaces AS w ON w.id = c.workspace_id \
          JOIN organizations AS o ON o.id = w.org_id \
          JOIN users AS u ON u.id = cm.user_id",
    );
    course.push_id(sql, " WHERE cm.container_id = ");
    sql.push_bind(" AND c.kind = ", course_kind);
    course.push_org(sql, " AND w.org_id = ");
    sql.push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(" AND u.deleted_at IS NULL")
        .push(" AND u.erased_at IS NULL")
        .push(" AND u.processing_suspended_at IS NULL")
        .push(&scope.same_organization(&[("cm", "c"), ("wm", "c"), ("w", "c")]))
        .push(" UNION SELECT im.user_id FROM ")
        .push(&inherited)
        .push(
            " AS im \
              JOIN containers AS c ON c.id = im.container_id \
              JOIN workspaces AS w ON w.id = c.workspace_id \
              JOIN users AS u ON u.id = im.user_id",
        );
    course.push_id(sql, " WHERE im.container_id = ");
    sql.push_bind(" AND c.kind = ", course_kind);
    course.push_org(sql, " AND im.org_id = ");
    sql.push(" AND w.deleted_at IS NULL")
        .push(" AND u.deleted_at IS NULL")
        .push(" AND u.erased_at IS NULL")
        .push(" AND u.processing_suspended_at IS NULL")
        .push(&scope.same_organization(&[("im", "c"), ("c", "w")]))
        .push(")");
}

pub(crate) async fn require_active_course_member(
    scope: &mut Scope<'_>,
    course_id: &str,
    user_id: &str,
    org: Param,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM ");
    push_active_course_members_subquery(scope, &mut sql, course_id, org);
    sql.push_bind(" AS am WHERE am.user_id = ", Id(user_id));
    if !scope.exists(sql).await? {
        return Err(StoreError::not_found("member"));
    }
    Ok(())
}

/// Appends the subquery of the active enrolled members of the course of each row of
/// the relation the statement calls `claimed`, by its columns `course_id` and `org_id`.
pub(super) fn push_members_of_each_claimed(scope: &Scope<'_>, sql: &mut Sql) {
    push_members_of(scope, sql, &Course::OfEachClaimed);
}

/// The active enrolled members of each of `courses`, pairs of an organization and a
/// course of it, by the pair and in the order of their identifiers, asked in one query
/// and not one a course. A pair of no member is left out.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the query fails.
pub(super) async fn active_members_of_courses(
    scope: &mut Scope<'_>,
    courses: &[(String, String)],
) -> Result<HashMap<(String, String), Vec<String>>, StoreError> {
    let mut members: HashMap<(String, String), Vec<String>> = HashMap::new();
    if courses.is_empty() {
        return Ok(members);
    }
    let sql = members_of_courses_sql(scope, courses);
    for row in scope.fetch_all(sql).await? {
        members
            .entry((row.id(0)?, row.id(1)?))
            .or_default()
            .push(row.id(2)?);
    }
    Ok(members)
}

/// The query of the active enrolled members of `courses`, pairs of an organization and
/// a course of it: a row for each member of each, of the organization, the course and
/// the member, in the order of the members' identifiers.
pub(crate) fn members_of_courses_sql(scope: &Scope<'_>, courses: &[(String, String)]) -> Sql {
    let (orgs, ids): (Vec<&str>, Vec<&str>) = courses
        .iter()
        .map(|(org, course)| (org.as_str(), course.as_str()))
        .unzip();
    let mut sql = scope.sql("SELECT claimed.org_id, claimed.course_id, am.user_id FROM unnest(");
    sql.bind(Ids(&orgs))
        .push_bind("::uuid[], ", Ids(&ids))
        .push("::uuid[]) AS claimed (org_id, course_id) CROSS JOIN LATERAL ");
    push_members_of_each_claimed(scope, &mut sql);
    sql.push(" AS am ORDER BY am.user_id");
    sql
}
