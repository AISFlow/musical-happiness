//! Course exams (`course_exams`) and strictly personal exam scores (`exam_scores`).
//!
//! Individual scores and notes are never returned for any user other than the authenticated
//! caller. Aggregate statistics (`average_score`, `published_score_bucket`) are disclosed
//! only from a frozen snapshot created when a course administrator explicitly publishes
//! results (`publish_course_exam_results`), requiring at least [`MIN_SCORERS_TO_PUBLISH`]
//! active scorers and rounded to 0.1 / buckets of 5 so neither learners nor administrators
//! can reverse-engineer an individual score via time-differencing.
//!
//! Rows survive soft deletion of a course into the trash and are removed on permanent
//! purge ([`forget_gone_containers`]). Personal `exam_scores` rows are deleted when a user
//! is removed from a workspace ([`forget_user_in_workspace`]), ends an org-admin joining
//! ([`forget_user_in_workspace_unjoined`]), leaves an organization
//! ([`forget_user_in_organization`]), or has their account erased.

use std::collections::BTreeMap;

use fvoci_model::{
    ContainerKind, CourseExam, CourseExamChange, ExamDateChange, MyExamScore, ValidatedNewExam,
    is_id, new_id,
};

mod results;
mod stored;

pub use results::{ExamPublishError, ExamScoreOutcome};
use stored::{EXAM_COLUMNS, StoredExam};

use crate::Store;
use crate::course_cleanup::{self, PersonalCourseTable};
use crate::course_meetings::{push_active_course_members_subquery, require_live_course};
use crate::db::{FromRow, Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// Minimum active enrolled course members with a recorded score required to publish an
/// exam result snapshot.
pub const MIN_SCORERS_TO_PUBLISH: u32 = 5;

/// Minimum growth in active scorer count over the last published snapshot required
/// before recomputing exam results. A count that fell, or rose by less, never yields a
/// new snapshot: two snapshots one scorer apart would give away that scorer's score.
pub const MIN_SCORER_DELTA_TO_REPUBLISH: u32 = 3;

/// Caller perspective determining which exam aggregates and personal scores are returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExamViewer<'a> {
    /// Unjoined open-course reader (`score_count = 0`, no personal score, no snapshot).
    Unjoined,
    /// Enrolled non-manager course member (`score_count` floored to a multiple of `5` so
    /// exact scorer increments remain hidden, caller's own `my_score`, and frozen snapshot
    /// when published).
    Learner(&'a str),
    /// Enrolled course role manager (`ManageRoles`: exact `score_count` so publication
    /// readiness is visible, caller's own `my_score`, and frozen snapshot when published).
    Manager(&'a str),
}

impl<'a> ExamViewer<'a> {
    const fn user_id(self) -> Option<&'a str> {
        match self {
            Self::Unjoined => None,
            Self::Learner(uid) | Self::Manager(uid) => Some(uid),
        }
    }
}

impl Store {
    /// Lists all exams of live course `course_id`, ordered by `exam_date ASC NULLS LAST,
    /// created_at ASC, id ASC`.
    ///
    /// Returns `my_score` strictly for the caller when enrolled, `score_count` floored to a
    /// multiple of `5` for [`ExamViewer::Learner`] or exact for [`ExamViewer::Manager`],
    /// and the frozen snapshot (`average_score`, `results_published_at`,
    /// `published_score_bucket`) if and only if results are currently published.
    /// [`ExamViewer::Unjoined`] omits `my_score` and suppresses all aggregates.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn list_course_exams(
        &self,
        course_id: &str,
        viewer: ExamViewer<'_>,
    ) -> Result<Vec<CourseExam>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql([
                "SELECT ",
                EXAM_COLUMNS,
                " FROM course_exams AS e \
                 JOIN containers AS c ON c.id = e.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 WHERE e.container_id = ",
            ]);
            sql.bind(Id(course_id))
                .push_bind(" AND e.org_id = ", org.clone())
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push_bind(" AND w.org_id = ", org.clone())
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("e", "c"), ("c", "w")]))
                .push(
                    " ORDER BY CASE WHEN e.exam_date IS NULL THEN 1 ELSE 0 END, \
                     e.exam_date ASC, e.created_at ASC, e.id ASC",
                );
            let rows = scope.fetch_all(sql).await?;
            let mut stored = Vec::with_capacity(rows.len());
            for row in &rows {
                stored.push(StoredExam::from_row(row)?);
            }
            if stored.is_empty() {
                return Ok(Vec::new());
            }
            let Some(uid) = viewer.user_id() else {
                return Ok(stored
                    .into_iter()
                    .map(StoredExam::into_unjoined_view)
                    .collect());
            };
            let mut counts = fetch_exam_counts(scope, course_id, &org, None).await?;
            let mut my_scores = fetch_my_scores(scope, course_id, &org, uid, None).await?;
            Ok(stored
                .into_iter()
                .map(|item| {
                    let count = counts.remove(&item.exam.id).unwrap_or(0);
                    let mine = my_scores.remove(&item.exam.id);
                    item.into_view(viewer, count, mine)
                })
                .collect())
        })
        .await
    }

    /// Creates a new exam on live course `course_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn create_course_exam(
        &self,
        course_id: &str,
        new: &ValidatedNewExam,
    ) -> Result<CourseExam, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let id = new_id();
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO course_exams \
                 (id, org_id, container_id, title, exam_date, deadline_tz_mode, max_score, \
                  description, created_at, updated_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", org)
                .push_bind(", ", Id(course_id))
                .push_bind(", ", &new.title)
                .push_bind(", ", Param::OptText(new.exam_date.clone()))
                .push_bind(", ", new.deadline_tz_mode.as_str())
                .push_bind(", ", new.max_score)
                .push_bind(", ", &new.description)
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            Ok(CourseExam {
                id,
                container_id: course_id.to_owned(),
                title: new.title.clone(),
                exam_date: new.exam_date.clone(),
                deadline_tz_mode: new.deadline_tz_mode,
                max_score: new.max_score,
                description: new.description.clone(),
                created_at: now,
                updated_at: now,
                my_score: None,
                average_score: None,
                score_count: 0,
                results_published_at: None,
                published_score_bucket: None,
            })
        })
        .await
    }

    /// Updates an exam of live course `course_id` and returns the updated view for
    /// `viewer` under the same snapshot visibility rules as [`Store::list_course_exams`].
    ///
    /// Changing `max_score` intentionally does not inspect other members' stored scores
    /// so it cannot be used as an oracle to probe private scores.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn patch_course_exam(
        &self,
        course_id: &str,
        exam_id: &str,
        viewer: ExamViewer<'_>,
        change: &CourseExamChange,
    ) -> Result<CourseExam, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut existing = fetch_exam_for_update(scope, course_id, exam_id, &org).await?;
            let now = scope.now_millis();
            let title = change
                .title
                .as_deref()
                .unwrap_or(&existing.exam.title)
                .to_owned();
            let exam_date = match &change.exam_date {
                ExamDateChange::Keep => existing.exam.exam_date.clone(),
                ExamDateChange::Clear => None,
                ExamDateChange::Set(date) => Some(date.clone()),
            };
            let mode = change
                .deadline_tz_mode
                .unwrap_or(existing.exam.deadline_tz_mode);
            let max_score = change.max_score.unwrap_or(existing.exam.max_score);
            let description = change
                .description
                .as_deref()
                .unwrap_or(&existing.exam.description)
                .to_owned();
            let mut sql = scope.sql("UPDATE course_exams SET title = ");
            sql.changing_no_access()
                .bind(&title)
                .push_bind(", exam_date = ", Param::OptText(exam_date.clone()))
                .push_bind(", deadline_tz_mode = ", mode.as_str())
                .push_bind(", max_score = ", max_score)
                .push_bind(", description = ", &description)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(exam_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            scope.execute(sql).await?;

            existing.exam.title = title;
            existing.exam.exam_date = exam_date;
            existing.exam.deadline_tz_mode = mode;
            existing.exam.max_score = max_score;
            existing.exam.description = description;
            existing.exam.updated_at = now;

            view_for_single_exam(scope, course_id, &org, exam_id, viewer, existing, None).await
        })
        .await
    }

    /// Permanently deletes an exam of live course `course_id` and all associated
    /// `exam_scores` rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_course_exam(
        &self,
        course_id: &str,
        exam_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(exam_id) {
            return Err(StoreError::not_found("exam"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut sql = scope.sql("DELETE FROM course_exams WHERE id = ");
            sql.changing_no_access()
                .bind(Id(exam_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("exam"));
            }
            let mut sql = scope.sql("DELETE FROM exam_scores WHERE exam_id = ");
            sql.changing_no_access()
                .bind(Id(exam_id))
                .push_bind(" AND org_id = ", org);
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }
}

async fn view_for_single_exam(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: &Param,
    exam_id: &str,
    viewer: ExamViewer<'_>,
    existing: StoredExam,
    known_count: Option<u32>,
) -> Result<CourseExam, StoreError> {
    let Some(uid) = viewer.user_id() else {
        return Ok(existing.into_unjoined_view());
    };
    let count = match known_count {
        Some(c) => c,
        None => fetch_exam_counts(scope, course_id, org, Some(exam_id))
            .await?
            .remove(exam_id)
            .unwrap_or(0),
    };
    let mine = fetch_my_scores(scope, course_id, org, uid, Some(exam_id))
        .await?
        .remove(exam_id);
    Ok(existing.into_view(viewer, count, mine))
}

async fn fetch_exam_for_update(
    scope: &mut Scope<'_>,
    course_id: &str,
    exam_id: &str,
    org: &Param,
) -> Result<StoredExam, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        EXAM_COLUMNS,
        " FROM course_exams AS e WHERE e.id = ",
    ]);
    sql.bind(Id(exam_id))
        .push_bind(" AND e.org_id = ", org.clone())
        .push_bind(" AND e.container_id = ", Id(course_id))
        .push_lock(scope.row_lock(LockRank::CourseItem, exam_id, RowLock::Update));
    scope.one(sql, "exam").await
}

async fn fetch_exam_counts(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: &Param,
    exam_id: Option<&str>,
) -> Result<BTreeMap<String, u32>, StoreError> {
    let mut sql = scope.sql(
        "SELECT es.exam_id, COUNT(*) \
         FROM exam_scores AS es \
         JOIN ",
    );
    push_active_course_members_subquery(scope, &mut sql, course_id, org.clone());
    sql.push(" AS am ON am.user_id = es.user_id WHERE es.container_id = ")
        .bind(Id(course_id))
        .push_bind(" AND es.org_id = ", org.clone());
    if let Some(eid) = exam_id {
        sql.push_bind(" AND es.exam_id = ", Id(eid));
    }
    sql.push(" GROUP BY es.exam_id");
    let mut counts = BTreeMap::new();
    for row in scope.fetch_all(sql).await? {
        let count = u32::try_from(row.int(1)?.max(0)).unwrap_or(u32::MAX);
        if count > 0 {
            counts.insert(row.id(0)?, count);
        }
    }
    Ok(counts)
}

async fn fetch_my_scores(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: &Param,
    user_id: &str,
    exam_id: Option<&str>,
) -> Result<BTreeMap<String, MyExamScore>, StoreError> {
    let mut sql = scope.sql(
        "SELECT exam_id, score, note, updated_at \
         FROM exam_scores WHERE container_id = ",
    );
    sql.bind(Id(course_id))
        .push_bind(" AND org_id = ", org.clone())
        .push_bind(" AND user_id = ", Id(user_id));
    if let Some(eid) = exam_id {
        sql.push_bind(" AND exam_id = ", Id(eid));
    }
    let mut scores = BTreeMap::new();
    for row in scope.fetch_all(sql).await? {
        scores.insert(
            row.id(0)?,
            MyExamScore {
                score: row.float(1)?,
                note: row.text(2)?,
                updated_at: row.time(3)?,
            },
        );
    }
    Ok(scores)
}

/// Removes `course_exams` and `exam_scores` rows of courses that are gone for good:
/// neither live in `containers` nor awaiting restore in `deleted_containers`.
pub(crate) async fn forget_gone_containers(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "DELETE FROM course_exams WHERE NOT EXISTS \
         (SELECT 1 FROM containers AS c WHERE c.id = course_exams.container_id",
    );
    sql.changing_no_access()
        .push(&scope.same_organization(&[("c", "course_exams")]))
        .push(
            ") AND NOT EXISTS \
             (SELECT 1 FROM deleted_containers AS d WHERE d.id = course_exams.container_id",
        )
        .push(&scope.same_organization(&[("d", "course_exams")]))
        .push(")");
    scope.execute(sql).await?;

    let mut sql = scope.sql(
        "DELETE FROM exam_scores WHERE NOT EXISTS \
         (SELECT 1 FROM course_exams AS e WHERE e.id = exam_scores.exam_id",
    );
    sql.changing_no_access()
        .push(&scope.same_organization(&[("e", "exam_scores")]))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Deletes every `exam_scores` row of `user_id` for courses belonging to `workspace_id`
/// (both live and in the trash).
pub(crate) async fn forget_user_in_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    course_cleanup::forget_user_in_workspace(
        scope,
        PersonalCourseTable::ExamScores,
        workspace_id,
        user_id,
    )
    .await
}

/// Deletes `exam_scores` rows of `user_id` in `workspace_id` for courses where `user_id`
/// no longer holds any direct or inherited membership (called when an org admin ends
/// their joining).
pub(crate) async fn forget_user_in_workspace_unjoined(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    course_cleanup::forget_user_in_workspace_unjoined(
        scope,
        PersonalCourseTable::ExamScores,
        workspace_id,
        user_id,
    )
    .await
}

/// Deletes every `exam_scores` row of `user_id` belonging to the scope's organization,
/// without touching scores stored in other organizations or the user's personal space.
pub(crate) async fn forget_user_in_organization(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    course_cleanup::forget_user_in_organization(scope, PersonalCourseTable::ExamScores, user_id)
        .await
}
