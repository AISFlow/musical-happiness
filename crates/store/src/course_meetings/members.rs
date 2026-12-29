//! Who a course's meetings are for: the course in use, and its active members.

use fvoci_model::ContainerKind;

use crate::containers::inherited_members_source;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Sql};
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

/// Appends the SQL subquery producing active enrolled `user_id` rows for live course
/// `course_id` in organization `org` (both direct `container_members` and inherited group
/// members who are active workspace members and not deleted/erased).
pub(crate) fn push_active_course_members_subquery(
    scope: &Scope<'_>,
    sql: &mut Sql,
    course_id: &str,
    org: Param,
) {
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
          JOIN users AS u ON u.id = cm.user_id \
          WHERE cm.container_id = ",
    )
    .bind(Id(course_id))
    .push_bind(" AND c.kind = ", course_kind)
    .push_bind(" AND w.org_id = ", org.clone())
    .push(" AND w.deleted_at IS NULL")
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
          JOIN users AS u ON u.id = im.user_id \
          WHERE im.container_id = ",
    )
    .bind(Id(course_id))
    .push_bind(" AND c.kind = ", course_kind)
    .push_bind(" AND im.org_id = ", org)
    .push(" AND w.deleted_at IS NULL")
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

pub(super) async fn active_course_member_ids(
    scope: &mut Scope<'_>,
    course_id: &str,
    org_id: &str,
) -> Result<Vec<String>, StoreError> {
    let org = Param::Id(Some(
        sqlx::types::Uuid::try_parse(org_id)
            .map_err(|_| StoreError::InvalidId(org_id.to_owned()))?,
    ));
    let mut sql = scope.sql("SELECT am.user_id FROM ");
    push_active_course_members_subquery(scope, &mut sql, course_id, org);
    sql.push(" AS am ORDER BY am.user_id");
    scope.all(sql).await
}
