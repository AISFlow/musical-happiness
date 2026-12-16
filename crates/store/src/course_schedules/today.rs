//! Workspace-level learning `'Today'` queries executed on a shared [`Scope`].

use std::collections::{BTreeMap, HashMap};

use fvoci_model::{
    BlockType, ContainerKinds, CourseOutlineNodes, DiaryDate, PublicContainers, UnitNode,
    UnitProgress, WorkspaceLearningToday, build_workspace_learning_today,
};

use super::NodeRow;
use crate::containers::{fetch_containers, select_containers_of_user};
use crate::db::{FromRow, Id, Param, Scope, Sql};
use crate::error::StoreError;

/// Computes learning `'Today'` for `user_id` inside `workspace_id` on an existing `scope`.
pub(crate) async fn workspace_learning_today_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    today: DiaryDate,
) -> Result<WorkspaceLearningToday, StoreError> {
    let org = scope.org()?;
    let courses = fetch_enrolled_courses(scope, workspace_id, user_id, org.clone()).await?;
    if courses.is_empty() {
        return Ok(WorkspaceLearningToday {
            today: today.to_string(),
            today_units: Vec::new(),
            overdue_units: Vec::new(),
        });
    }
    let course_ids: Vec<&str> = courses.iter().map(|(id, _)| id.as_str()).collect();
    let mut nodes_by_course = fetch_nodes_for_courses(scope, &course_ids).await?;
    let progress = fetch_my_progress_for_courses(scope, &course_ids, user_id, org).await?;
    let assembled: Vec<CourseOutlineNodes> = courses
        .into_iter()
        .map(|(course_id, course_title)| {
            let nodes = nodes_by_course.remove(&course_id).unwrap_or_default();
            CourseOutlineNodes {
                course_id,
                course_title,
                nodes,
            }
        })
        .collect();
    Ok(build_workspace_learning_today(&assembled, &progress, today))
}

/// Builds the query fetching enrolled live courses in `workspace_id` for `user_id`.
pub(crate) fn enrolled_courses_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
) -> Sql {
    let mut sql = select_containers_of_user(
        scope,
        user_id,
        PublicContainers::Exclude,
        ContainerKinds::COURSES,
    );
    sql.push_bind(" AND b.workspace_id = ", Id(workspace_id))
        .push_bind(
            " AND EXISTS (SELECT 1 FROM workspaces AS w \
             JOIN organizations AS o ON o.id = w.org_id \
             WHERE w.id = b.workspace_id AND w.org_id = ",
            org,
        )
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("w", "b")]))
        .push(") ORDER BY b.created_at, b.id");
    sql
}

/// Fetches `(course_id, course_title)` for live courses in `workspace_id` where `user_id`
/// holds an enrolled membership (direct role or inherited group role), oldest first.
async fn fetch_enrolled_courses(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
) -> Result<Vec<(String, String)>, StoreError> {
    let sql = enrolled_courses_sql(scope, workspace_id, user_id, org);
    let containers = fetch_containers(scope, sql).await?;
    Ok(containers.into_iter().map(|c| (c.id, c.title)).collect())
}

async fn fetch_nodes_for_courses(
    scope: &mut Scope<'_>,
    course_ids: &[&str],
) -> Result<HashMap<String, Vec<UnitNode>>, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, parent_id, type, title, fields, created_at, updated_at, container_id \
         FROM blocks WHERE container_id IN (",
    );
    sql.bind_list(course_ids.iter().copied().map(Id))
        .push(") AND type IN (")
        .bind_list([BlockType::Unit.as_str(), BlockType::Chapter.as_str()])
        .push(")");
    let rows = scope.fetch_all(sql).await?;
    let mut by_course: HashMap<String, Vec<UnitNode>> = HashMap::new();
    for row in &rows {
        let course_id = row.id(7)?;
        let node = NodeRow::from_row(row)?.node;
        by_course.entry(course_id).or_default().push(node);
    }
    Ok(by_course)
}

async fn fetch_my_progress_for_courses(
    scope: &mut Scope<'_>,
    course_ids: &[&str],
    user_id: &str,
    org: Param,
) -> Result<BTreeMap<String, UnitProgress>, StoreError> {
    let mut sql = scope.sql(
        "SELECT up.unit_id, up.completed_at, up.planned_date, up.last_position, up.updated_at \
         FROM unit_progress AS up \
         WHERE up.user_id = ",
    );
    sql.bind(Id(user_id))
        .push(" AND up.container_id IN (")
        .bind_list(course_ids.iter().copied().map(Id))
        .push(")")
        .push_bind(" AND up.org_id = ", org);
    let rows = scope.fetch_all(sql).await?;
    let mut map = BTreeMap::new();
    for row in &rows {
        let progress = UnitProgress::from_row(row)?;
        map.insert(progress.unit_id.clone(), progress);
    }
    Ok(map)
}
