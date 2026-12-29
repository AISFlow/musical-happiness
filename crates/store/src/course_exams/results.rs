//! The scores people give themselves for an exam, and the results published from them once
//! enough have: publishing, taking back, and the aggregate both are read from.

use fvoci_model::{ContainerKind, CourseExam, MyExamScore, ValidatedMyExamScore, is_id};

use super::stored::StoredExam;
use super::{
    ExamViewer, MIN_SCORER_DELTA_TO_REPUBLISH, MIN_SCORERS_TO_PUBLISH, fetch_exam_for_update,
    view_for_single_exam,
};
use crate::Store;
use crate::course_meetings::{
    push_active_course_members_subquery, require_active_course_member, require_live_course,
};
use crate::db::{Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// Outcome of recording the caller's personal exam score.
#[derive(Debug, Clone, PartialEq)]
pub enum ExamScoreOutcome {
    /// The caller's score was saved.
    Saved(MyExamScore),
    /// The score exceeded the exam's configured `max_score`.
    ExceedsMaxScore {
        /// The exam's current maximum score.
        max_score: f64,
    },
}

/// Reason publishing or republishing exam results was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExamPublishError {
    /// Fewer than [`MIN_SCORERS_TO_PUBLISH`] active course members have recorded a score.
    TooFewScorers {
        /// Current active scorer count.
        active_scorers: u32,
        /// Minimum active scorers required (`5`).
        minimum: u32,
    },
    /// Results are published and the active scorer count has not grown by at least
    /// [`MIN_SCORER_DELTA_TO_REPUBLISH`] over the previous snapshot (a count that fell
    /// counts as no growth).
    TooFewChangesSincePublish {
        /// Current active scorer count.
        current_scorers: u32,
        /// Active scorer count recorded at the previous publication.
        previous_scorers: u32,
        /// Minimum growth over the previous snapshot required (`3`).
        minimum_delta: u32,
    },
}

impl std::fmt::Display for ExamPublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooFewScorers {
                active_scorers,
                minimum,
            } => write!(
                f,
                "exam results require at least {minimum} active member scores to publish (currently {active_scorers})"
            ),
            Self::TooFewChangesSincePublish {
                current_scorers,
                previous_scorers,
                minimum_delta,
            } => write!(
                f,
                "republishing exam results requires at least {minimum_delta} more active member scores than the last snapshot ({previous_scorers} -> {current_scorers})"
            ),
        }
    }
}

impl std::error::Error for ExamPublishError {}

impl Store {
    /// Publishes or republishes the coarse exam result snapshot (`averageScore` rounded to
    /// `0.1`, `publishedScoreBucket` rounded down to a multiple of `5`) on live course
    /// `course_id`.
    ///
    /// Requires at least [`MIN_SCORERS_TO_PUBLISH`] active enrolled course members with a
    /// recorded score. When a previous snapshot exists, recomputing requires the scorer
    /// count to have grown by at least [`MIN_SCORER_DELTA_TO_REPUBLISH`] over it, so the
    /// snapshots of one exam only ever count more scorers (5 → 9 → 6 would leave the first
    /// and the last one scorer apart). Otherwise, while currently published, the call is
    /// refused with [`ExamPublishError::TooFewChangesSincePublish`]; while currently
    /// unpublished, it restores the frozen snapshot without recomputing, so
    /// unpublish/republish cannot probe a single score either.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn publish_course_exam_results(
        &self,
        course_id: &str,
        exam_id: &str,
        viewer: ExamViewer<'_>,
    ) -> Result<Result<CourseExam, ExamPublishError>, StoreError> {
        if !is_id(exam_id) {
            return Err(StoreError::not_found("exam"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut existing = fetch_exam_for_update(scope, course_id, exam_id, &org).await?;
            let (count, raw_avg) =
                fetch_single_exam_aggregate(scope, course_id, &org, exam_id).await?;
            if count < MIN_SCORERS_TO_PUBLISH {
                return Ok(Err(ExamPublishError::TooFewScorers {
                    active_scorers: count,
                    minimum: MIN_SCORERS_TO_PUBLISH,
                }));
            }
            if let Some(previous_scorers) = existing.published_submission_count
                && count < previous_scorers.saturating_add(MIN_SCORER_DELTA_TO_REPUBLISH)
            {
                if existing.results_published_at.is_some() {
                    return Ok(Err(ExamPublishError::TooFewChangesSincePublish {
                        current_scorers: count,
                        previous_scorers,
                        minimum_delta: MIN_SCORER_DELTA_TO_REPUBLISH,
                    }));
                }
                let now = scope.now_millis();
                republish_frozen(scope, course_id, exam_id, &org, &mut existing, now).await?;
                let view = view_for_single_exam(
                    scope,
                    course_id,
                    &org,
                    exam_id,
                    viewer,
                    existing,
                    Some(count),
                )
                .await?;
                return Ok(Ok(view));
            }
            let rounded = (raw_avg.unwrap_or(0.0) * 10.0).round() / 10.0;
            let rounded_avg = if rounded == 0.0 { 0.0 } else { rounded };
            let bucket = (count / 5) * 5;
            let now = scope.now_millis();

            let mut sql = scope.sql("UPDATE course_exams SET results_published_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(", published_average_score = ", rounded_avg)
                .push_bind(", published_score_bucket = ", i64::from(bucket))
                .push_bind(", published_submission_count = ", i64::from(count))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(exam_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            scope.execute(sql).await?;

            existing.exam.updated_at = now;
            existing.results_published_at = Some(now);
            existing.published_average_score = Some(rounded_avg);
            existing.published_score_bucket = Some(bucket);
            existing.published_submission_count = Some(count);

            let view = view_for_single_exam(
                scope,
                course_id,
                &org,
                exam_id,
                viewer,
                existing,
                Some(count),
            )
            .await?;
            Ok(Ok(view))
        })
        .await
    }

    /// Unpublishes the exam result snapshot on live course `course_id`, hiding the snapshot
    /// (`results_published_at = NULL`) while preserving the last snapshot's baseline so
    /// subsequent republication still enforces [`MIN_SCORER_DELTA_TO_REPUBLISH`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn unpublish_course_exam_results(
        &self,
        course_id: &str,
        exam_id: &str,
        viewer: ExamViewer<'_>,
    ) -> Result<CourseExam, StoreError> {
        if !is_id(exam_id) {
            return Err(StoreError::not_found("exam"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut existing = fetch_exam_for_update(scope, course_id, exam_id, &org).await?;
            let now = scope.now_millis();

            let mut sql =
                scope.sql("UPDATE course_exams SET results_published_at = NULL, updated_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE id = ", Id(exam_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            scope.execute(sql).await?;

            existing.exam.updated_at = now;
            existing.results_published_at = None;

            view_for_single_exam(scope, course_id, &org, exam_id, viewer, existing, None).await
        })
        .await
    }

    /// Creates or updates the calling learner's own personal score on `exam_id` of live
    /// course `course_id`.
    ///
    /// Enforces `0 <= score <= exam.max_score` and active course enrollment atomically
    /// inside the transaction while locking the exam, workspace membership, and user rows
    /// on PostgreSQL.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `user_id` is not an identifier,
    /// [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist or `user_id` is not
    /// an active enrolled member of `course_id`, and [`StoreError::Database`] if a
    /// statement fails.
    pub async fn upsert_my_exam_score(
        &self,
        course_id: &str,
        exam_id: &str,
        user_id: &str,
        input: &ValidatedMyExamScore,
    ) -> Result<ExamScoreOutcome, StoreError> {
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let (workspace_id, max_score) =
                require_live_exam(scope, course_id, exam_id, &org).await?;
            require_active_workspace_user(scope, &workspace_id, user_id).await?;
            require_active_course_member(scope, course_id, user_id, org.clone()).await?;
            if !input.score.is_finite() || input.score < 0.0 || input.score > max_score {
                return Ok(ExamScoreOutcome::ExceedsMaxScore { max_score });
            }
            let score = if input.score == 0.0 { 0.0 } else { input.score };
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO exam_scores \
                 (exam_id, org_id, container_id, user_id, score, note, updated_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(exam_id))
                .push_bind(", ", org)
                .push_bind(", ", Id(course_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", score)
                .push_bind(", ", &input.note)
                .push_bind(", ", Time(now))
                .push(
                    ") ON CONFLICT (exam_id, org_id, user_id) \
                     DO UPDATE SET score = excluded.score, note = excluded.note, \
                     updated_at = excluded.updated_at",
                );
            scope.execute(sql).await?;
            Ok(ExamScoreOutcome::Saved(MyExamScore {
                score,
                note: input.note.clone(),
                updated_at: now,
            }))
        })
        .await
    }

    /// Deletes the calling learner's own personal score on `exam_id` of live course
    /// `course_id`. Succeeds idempotently if the exam exists and the caller has no score.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or exam does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_my_exam_score(
        &self,
        course_id: &str,
        exam_id: &str,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_exam(scope, course_id, exam_id, &org).await?;
            let mut sql = scope.sql("DELETE FROM exam_scores WHERE exam_id = ");
            sql.changing_no_access()
                .bind(Id(exam_id))
                .push_bind(" AND org_id = ", org)
                .push_bind(" AND user_id = ", Id(user_id));
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }
}

async fn republish_frozen(
    scope: &mut Scope<'_>,
    course_id: &str,
    exam_id: &str,
    org: &Param,
    existing: &mut StoredExam,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE course_exams SET results_published_at = ");
    sql.changing_no_access()
        .bind(Time(now))
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE id = ", Id(exam_id))
        .push_bind(" AND org_id = ", org.clone())
        .push_bind(" AND container_id = ", Id(course_id));
    scope.execute(sql).await?;
    existing.exam.updated_at = now;
    existing.results_published_at = Some(now);
    Ok(())
}

async fn require_live_exam(
    scope: &mut Scope<'_>,
    course_id: &str,
    exam_id: &str,
    org: &Param,
) -> Result<(String, f64), StoreError> {
    let mut sql = scope.sql(
        "SELECT c.workspace_id, e.max_score \
         FROM course_exams AS e \
         JOIN containers AS c ON c.id = e.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE e.id = ",
    );
    sql.bind(Id(exam_id))
        .push_bind(" AND e.org_id = ", org.clone())
        .push_bind(" AND e.container_id = ", Id(course_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("e", "c"), ("c", "w")]));
    sql.push_lock(scope.row_lock(LockRank::CourseItem, exam_id, RowLock::KeyShare.of("e")));
    scope.one(sql, "exam").await
}

async fn require_active_workspace_user(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut member = scope.sql("SELECT 1 FROM workspace_members WHERE workspace_id = ");
    member
        .bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_lock(scope.row_lock(
            LockRank::WorkspaceMembers,
            &format!("{workspace_id}:{user_id}"),
            RowLock::Share,
        ));
    if !scope.exists(member).await? {
        return Err(StoreError::not_found("exam"));
    }
    let mut user = scope.sql("SELECT 1 FROM users WHERE id = ");
    user.bind(Id(user_id))
        .push(" AND deleted_at IS NULL")
        .push(" AND erased_at IS NULL")
        .push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::KeyShare));
    if !scope.exists(user).await? {
        return Err(StoreError::not_found("exam"));
    }
    Ok(())
}

async fn fetch_single_exam_aggregate(
    scope: &mut Scope<'_>,
    course_id: &str,
    org: &Param,
    exam_id: &str,
) -> Result<(u32, Option<f64>), StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(*), AVG(es.score) \
         FROM exam_scores AS es \
         JOIN ",
    );
    push_active_course_members_subquery(scope, &mut sql, course_id, org.clone());
    sql.push(" AS am ON am.user_id = es.user_id WHERE es.container_id = ")
        .bind(Id(course_id))
        .push_bind(" AND es.org_id = ", org.clone())
        .push_bind(" AND es.exam_id = ", Id(exam_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok((0, None));
    };
    let count = u32::try_from(row.int(0)?.max(0)).unwrap_or(u32::MAX);
    let avg = row.opt_float(1)?.filter(|v| v.is_finite());
    Ok((count, avg))
}
