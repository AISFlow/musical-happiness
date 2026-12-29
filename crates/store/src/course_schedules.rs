//! Shared course schedules (`course_schedules`), shared/personal redistribution,
//! personal planned-date overrides, and workspace today/overdue queries.
//!
//! Shared schedule rows survive soft deletion of a course into the trash and are removed
//! on permanent purge ([`forget_gone_containers`]). Every personal planned-date read and
//! write is strictly scoped to the calling user (`user_id`) and the handle's
//! organization.

use fvoci_model::{
    Block, ContainerKind, CourseSchedule, DiaryDate, JsonMap, StudyDays, UnitNode,
    ValidatedCourseSchedule, WorkspaceLearningToday,
};

pub(crate) mod today;
mod unit_dates;
pub(crate) use today::workspace_learning_today_in;

use crate::Store;
use crate::containers::lock_container_of_kind;
use crate::db::{FromRow, Id, LockRank, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use unit_dates::assign_shared_unit_dates;

/// Metadata-only unit/chapter row paired with its decoded `fields` map (never reads `body`).
pub(super) struct NodeRow {
    pub(super) node: UnitNode,
    fields: JsonMap,
}

impl Store {
    /// Returns the saved shared schedule for live course `course_id`, if one exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::Corrupt`] if stored `study_days` is outside `1..=127`, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn get_course_schedule(
        &self,
        course_id: &str,
    ) -> Result<Option<CourseSchedule>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            fetch_course_schedule(scope, course_id, org).await
        })
        .await
    }

    /// Creates or updates the shared schedule of live course `course_id`. When
    /// `schedule.auto_assign` is `true`, proportionally assigns every live unit's shared
    /// `scheduledDate` in the same transaction and returns the IDs of modified units.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course in a live workspace
    /// and organization, and [`StoreError::Database`] if a statement fails.
    pub async fn upsert_course_schedule(
        &self,
        course_id: &str,
        schedule: &ValidatedCourseSchedule,
        user_id: &str,
    ) -> Result<(CourseSchedule, Vec<String>), StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course_locked(scope, course_id, org.clone()).await?;
            let saved = upsert_schedule_row(scope, course_id, schedule, org).await?;
            let updated_ids = if schedule.auto_assign {
                assign_shared_unit_dates(
                    scope,
                    course_id,
                    schedule.start_date,
                    schedule.target_date,
                    schedule.study_days,
                    user_id,
                )
                .await?
            } else {
                Vec::new()
            };
            Ok((saved, updated_ids))
        })
        .await
    }

    /// Deletes the saved shared schedule of live course `course_id` (idempotent when no
    /// schedule row exists). Does not alter unit `scheduledDate` fields or personal
    /// progress rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_course_schedule(&self, course_id: &str) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course_locked(scope, course_id, org.clone()).await?;
            let mut sql = scope.sql("DELETE FROM course_schedules WHERE container_id = ");
            sql.changing_no_access()
                .bind(Id(course_id))
                .push_bind(" AND org_id = ", org);
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Returns the calling learner's incomplete units due `today` and overdue across all
    /// live courses in `workspace_id` where `user_id` is enrolled (direct course member
    /// or workspace worker with an inherited group role).
    ///
    /// Never reads another user's `unit_progress` rows and never exposes private courses
    /// the caller is not enrolled in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn get_workspace_learning_today(
        &self,
        workspace_id: &str,
        user_id: &str,
        today: DiaryDate,
    ) -> Result<WorkspaceLearningToday, StoreError> {
        self.with_conn(async |scope| {
            workspace_learning_today_in(scope, workspace_id, user_id, today).await
        })
        .await
    }
}

pub(crate) async fn fetch_course_schedule(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: Param,
) -> Result<Option<CourseSchedule>, StoreError> {
    let mut sql = scope.sql(
        "SELECT cs.start_date, cs.target_date, CAST(cs.study_days AS BIGINT), \
         cs.updated_at \
         FROM course_schedules AS cs \
         JOIN containers AS c ON c.id = cs.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE cs.container_id = ",
    );
    sql.bind(Id(course_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push_bind(" AND w.org_id = ", org)
        .push(" AND cs.org_id = w.org_id")
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("cs", "c"), ("c", "w")]));
    scope.first(sql).await
}

/// Verifies `course_id` is a live course in a live workspace and organization while
/// holding an exclusive row lock on the course container.
async fn require_live_course_locked(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: Param,
) -> Result<(), StoreError> {
    if lock_container_of_kind(scope, course_id).await? != Some(ContainerKind::Course) {
        return Err(StoreError::not_found("course"));
    }
    let mut sql = scope.sql(
        "SELECT 1 FROM containers AS c \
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
    if !scope.exists(sql).await? {
        return Err(StoreError::not_found("course"));
    }
    Ok(())
}

/// Locks the live course container (`FOR KEY SHARE` on PostgreSQL) and returns its
/// workspace identifier.
async fn lock_live_course_for_learner(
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

/// Locks `workspace_members` (`FOR SHARE`) and `users` (`FOR KEY SHARE`), ensuring
/// `user_id` is an active enrolled member of `course_id` in `workspace_id`.
async fn lock_active_learner(
    scope: &mut Scope<'_>,
    course_id: &str,
    workspace_id: &str,
    user_id: &str,
    org: Param,
) -> Result<(), StoreError> {
    let mut member = scope.sql("SELECT 1 FROM workspace_members WHERE workspace_id = ");
    member
        .bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    member.push_lock(scope.row_lock(
        LockRank::WorkspaceMembers,
        &format!("{workspace_id}:{user_id}"),
        RowLock::Share,
    ));
    if !scope.exists(member).await? {
        return Err(StoreError::not_found("course"));
    }

    let mut user = scope.sql("SELECT 1 FROM users WHERE id = ");
    user.bind(Id(user_id))
        .push(" AND deleted_at IS NULL")
        .push(" AND erased_at IS NULL");
    user.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::KeyShare));
    if !scope.exists(user).await? {
        return Err(StoreError::not_found("course"));
    }
    crate::course_meetings::require_active_course_member(scope, course_id, user_id, org)
        .await
        .map_err(|error| {
            if error.is_not_found() {
                StoreError::not_found("course")
            } else {
                error
            }
        })
}

pub(crate) async fn upsert_schedule_row(
    scope: &mut Scope<'_>,
    course_id: &str,
    schedule: &ValidatedCourseSchedule,
    org: Param,
) -> Result<CourseSchedule, StoreError> {
    let now = scope.now_millis();
    let start = schedule.start_date.to_string();
    let target = schedule.target_date.to_string();
    let bits = i64::from(schedule.study_days.bits());
    let mut sql = scope.sql(
        "INSERT INTO course_schedules \
         (container_id, start_date, target_date, study_days, updated_at, org_id) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(course_id))
        .push_bind(", ", &start)
        .push_bind(", ", &target)
        .push_bind(", CAST(", bits)
        .push("::bigint AS SMALLINT)")
        .push_bind(", ", Time(now))
        .push_bind(", ", org)
        .push(
            ") ON CONFLICT (container_id, org_id) DO UPDATE SET \
             start_date = excluded.start_date, \
             target_date = excluded.target_date, \
             study_days = excluded.study_days, \
             updated_at = excluded.updated_at \
             RETURNING start_date, target_date, CAST(study_days AS BIGINT), updated_at",
        );
    scope.first(sql).await?.ok_or(StoreError::NoRows)
}

impl FromRow for NodeRow {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let fields = row.json_map(4, "fields")?;
        let node = UnitNode::from(Block {
            id: row.id(0)?,
            parent_id: row.id(1)?,
            block_type: crate::blocks::block_type_column(row, 2, "type")?,
            title: row.text(3)?,
            fields: fields.clone(),
            created_at: row.time(5)?,
            updated_at: row.time(6)?,
            ..Block::default()
        });
        Ok(NodeRow { node, fields })
    }
}

impl FromRow for CourseSchedule {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let raw_days = row.int(2)?;
        let study_days = u8::try_from(raw_days)
            .ok()
            .and_then(StudyDays::try_new)
            .ok_or_else(|| StoreError::Corrupt {
                column: "study_days",
                reason: format!("invalid study_days bitmask: {raw_days}"),
            })?
            .bits();
        Ok(CourseSchedule {
            start_date: row.text(0)?,
            target_date: row.text(1)?,
            study_days,
            updated_at: row.time(3)?,
        })
    }
}

/// Forgets shared schedules of courses that are gone for good: neither live in
/// `containers` nor awaiting restore in `deleted_containers` of the row's organization.
pub(crate) async fn forget_gone_containers(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "DELETE FROM course_schedules WHERE NOT EXISTS \
         (SELECT 1 FROM containers AS c WHERE c.id = course_schedules.container_id",
    );
    sql.changing_no_access()
        .push(&scope.same_organization(&[("c", "course_schedules")]))
        .push(
            ") AND NOT EXISTS \
             (SELECT 1 FROM deleted_containers AS d WHERE d.id = course_schedules.container_id",
        )
        .push(&scope.same_organization(&[("d", "course_schedules")]))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}
