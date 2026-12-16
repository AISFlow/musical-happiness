//! Workspace-level pending spaced-repetition review queries executed on a shared [`Scope`].

use fvoci_model::{
    BlockType, ContainerKind, TodayReviewItem, WorkspaceRole, days_between,
    suggested_next_interval_days,
};

use super::positive_u32;
use crate::containers::inherited_members_source;
use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// Builds the query listing pending reviews due on or before `today` in `workspace_id`.
pub(crate) fn workspace_today_reviews_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    today: &str,
) -> Result<Sql, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT ur.id, ur.unit_id, ur.container_id, c.title, b.title, \
         ur.scheduled_date, CAST(ur.interval_days AS BIGINT), ur.created_at, \
         ur.updated_at, c.properties \
         FROM unit_reviews AS ur \
         JOIN blocks AS b ON b.id = ur.unit_id \
         JOIN containers AS c ON c.id = b.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ur.user_id \
         WHERE ur.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" AND ur.org_id = ", org.clone())
        .push(" AND ur.completed_at IS NULL")
        .push_bind(" AND ur.scheduled_date <= ", today)
        .push(" AND b.container_id = ur.container_id")
        .push_bind(" AND b.type = ", BlockType::Unit.as_str())
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push(" AND c.is_template = false")
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("ur", "b"), ("b", "c"), ("c", "w"), ("wm", "w")]))
        .push(
            " AND (EXISTS (\
             SELECT 1 FROM container_members AS cm \
             WHERE cm.container_id = c.id AND cm.user_id = ur.user_id",
        )
        .push(&scope.same_organization(&[("cm", "c")]))
        .push(") OR (wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push(" AND EXISTS (SELECT 1 FROM ")
        .push(&inherited)
        .push(" AS im WHERE im.container_id = c.id AND im.user_id = ur.user_id")
        .push_bind(" AND im.org_id = ", org)
        .push(&scope.same_organization(&[("im", "c")]))
        .push("))) ORDER BY ur.scheduled_date ASC, ur.created_at ASC, ur.id ASC");
    Ok(sql)
}

/// Lists pending reviews due on or before `today` across enrolled courses of `workspace_id`.
pub(crate) async fn workspace_today_reviews_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    today: &str,
) -> Result<Vec<TodayReviewItem>, StoreError> {
    let sql = workspace_today_reviews_sql(scope, workspace_id, user_id, today)?;
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| today_review_from_row(row, today))
        .collect()
}

fn today_review_from_row(row: &Row, today: &str) -> Result<TodayReviewItem, StoreError> {
    let scheduled_date = row.text(5)?;
    let overdue = days_between(&scheduled_date, today).unwrap_or(0).max(0);
    let interval_days = positive_u32(row.int(6)?);
    let properties = row.json_map(9, "properties")?;
    let review_intervals = fvoci_model::course_review_intervals(&properties);
    let suggested = suggested_next_interval_days(Some(interval_days), &review_intervals);
    Ok(TodayReviewItem {
        id: row.id(0)?,
        unit_id: row.id(1)?,
        container_id: row.id(2)?,
        course_title: row.text(3)?,
        unit_title: row.text(4)?,
        scheduled_date,
        interval_days,
        overdue_days: u32::try_from(overdue).unwrap_or(u32::MAX),
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
        suggested_next_interval_days: suggested,
        review_intervals,
    })
}
