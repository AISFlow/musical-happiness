//! Personal spaced-repetition reviews (`unit_reviews`) and personal study notes
//! (`unit_notes`) on course units.
//!
//! Every personal read and write is scoped to the calling user (`user_id`) and the
//! handle's organization. Rows survive soft deletion of a unit or course into the trash
//! so restoration preserves them, and are cleaned up on permanent purge
//! ([`forget_gone_blocks`]), workspace removal ([`forget_user_in_workspace`]),
//! organization departure ([`forget_user_in_organization`]), and account erasure.

mod cleanup;
mod due;
mod notes;
pub(crate) mod today;

use std::collections::HashMap;

use fvoci_model::{
    BlockType, CompletedUnitReview, ContainerKind, NewUnitReview, ReviewStatusFilter,
    TodayReviewItem, UnitReview, is_id, new_id, suggested_next_interval_days,
};

pub(crate) use self::cleanup::{
    forget_gone_blocks, forget_user_in_organization, forget_user_in_workspace,
    forget_user_in_workspace_unjoined,
};
pub use self::due::DueReviewCandidate;
pub(crate) use self::today::workspace_today_reviews_in;
use crate::Store;
use crate::db::{FromRow, Id, Param, Row, Scope, Time};
use crate::error::StoreError;
use crate::unit_progress::require_live_unit;

impl Store {
    /// Lists the calling learner's reviews for live units of `course_id`, ordered by
    /// `scheduled_date ASC, created_at ASC, id ASC`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn list_my_course_reviews(
        &self,
        course_id: &str,
        user_id: &str,
        status: ReviewStatusFilter,
        unit_id: Option<&str>,
    ) -> Result<Vec<UnitReview>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql(
                "SELECT ur.id, ur.unit_id, ur.container_id, ur.scheduled_date, \
                 ur.completed_at, CAST(ur.interval_days AS BIGINT), ur.created_at, ur.updated_at \
                 FROM unit_reviews AS ur \
                 JOIN blocks AS b ON b.id = ur.unit_id \
                 JOIN containers AS c ON c.id = b.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 WHERE ur.container_id = ",
            );
            sql.bind(Id(course_id))
                .push_bind(" AND ur.user_id = ", Id(user_id))
                .push_bind(" AND ur.org_id = ", org.clone())
                .push(" AND b.container_id = ur.container_id")
                .push_bind(" AND b.type = ", BlockType::Unit.as_str())
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("ur", "b"), ("b", "c"), ("c", "w")]));
            match status {
                ReviewStatusFilter::All => {}
                ReviewStatusFilter::Pending => {
                    sql.push(" AND ur.completed_at IS NULL");
                }
                ReviewStatusFilter::Completed => {
                    sql.push(" AND ur.completed_at IS NOT NULL");
                }
            }
            if let Some(unit_id) = unit_id {
                sql.push_bind(" AND ur.unit_id = ", Id(unit_id));
            }
            sql.push(" ORDER BY ur.scheduled_date ASC, ur.created_at ASC, ur.id ASC");
            scope.all(sql).await
        })
        .await
    }

    /// Returns the latest `interval_days` per live unit of `course_id` for `user_id`
    /// (optionally narrowed to `unit_id`), used to compute `suggestedNextIntervalDays`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn latest_unit_review_intervals(
        &self,
        course_id: &str,
        user_id: &str,
        unit_id: Option<&str>,
    ) -> Result<HashMap<String, u32>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql(
                "SELECT ur.unit_id, CAST(ur.interval_days AS BIGINT) \
                 FROM unit_reviews AS ur \
                 JOIN blocks AS b ON b.id = ur.unit_id \
                 JOIN containers AS c ON c.id = b.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 WHERE ur.container_id = ",
            );
            sql.bind(Id(course_id))
                .push_bind(" AND ur.user_id = ", Id(user_id))
                .push_bind(" AND ur.org_id = ", org.clone())
                .push(" AND b.container_id = ur.container_id")
                .push_bind(" AND b.type = ", BlockType::Unit.as_str())
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("ur", "b"), ("b", "c"), ("c", "w")]));
            if let Some(unit_id) = unit_id {
                sql.push_bind(" AND ur.unit_id = ", Id(unit_id));
            }
            sql.push(" ORDER BY COALESCE(ur.completed_at, ur.created_at) DESC, ur.created_at DESC, ur.id DESC");
            let mut latest = HashMap::new();
            for row in scope.fetch_all(sql).await? {
                let unit = row.id(0)?;
                let interval = positive_u32(row.int(1)?);
                latest.entry(unit).or_insert(interval);
            }
            Ok(latest)
        })
        .await
    }

    /// Schedules a new personal review on a live unit of `course_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `user_id` is not an identifier,
    /// [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `unit_id` is not a live unit of `course_id` or the
    /// user is not an active workspace member, and [`StoreError::Database`] if a
    /// statement fails.
    pub async fn schedule_unit_review(
        &self,
        course_id: &str,
        unit_id: &str,
        user_id: &str,
        new: &NewUnitReview,
        now: Option<i64>,
    ) -> Result<UnitReview, StoreError> {
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_unit(scope, course_id, unit_id, user_id, org.clone()).await?;
            let now = now.unwrap_or_else(|| scope.now_millis());
            insert_review(scope, course_id, unit_id, user_id, org, new, now).await
        })
        .await
    }

    /// Marks the caller's review `review_id` as completed (idempotently preserving any
    /// existing `completed_at` and avoiding duplicate follow-up reviews on replay),
    /// computes `suggested_next_interval_days`, and optionally schedules a follow-up
    /// review atomically in the same transaction when transitioning from pending.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `user_id` is not an identifier,
    /// [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the review does not exist for this caller and course
    /// or its unit is no longer live, and [`StoreError::Database`] if a statement fails.
    pub async fn complete_unit_review(
        &self,
        course_id: &str,
        review_id: &str,
        user_id: &str,
        intervals: &[u32],
        next: Option<&NewUnitReview>,
        now: Option<i64>,
    ) -> Result<CompletedUnitReview, StoreError> {
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        if !is_id(review_id) {
            return Err(StoreError::not_found("unit review"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let unit_id =
                find_live_review_unit(scope, course_id, review_id, user_id, org.clone()).await?;
            // Acquire `blocks -> workspace_members -> users` before locking `unit_reviews`
            // so concurrent removal/erasure cannot deadlock on PostgreSQL.
            require_live_unit(scope, course_id, &unit_id, user_id, org.clone()).await?;
            let now = now.unwrap_or_else(|| scope.now_millis());
            let mut update = scope.sql("UPDATE unit_reviews SET completed_at = ");
            update
                .changing_no_access()
                .bind(Time(now))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(review_id))
                .push_bind(" AND container_id = ", Id(course_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org.clone())
                .push(" AND completed_at IS NULL")
                .push(
                    " RETURNING id, unit_id, container_id, scheduled_date, completed_at, \
                     CAST(interval_days AS BIGINT), created_at, updated_at",
                );
            let (review, transitioned) = match scope.fetch_optional(update).await? {
                Some(row) => (UnitReview::from_row(&row)?, true),
                None => (
                    fetch_review_row(scope, course_id, review_id, user_id, org.clone()).await?,
                    false,
                ),
            };
            let suggested = suggested_next_interval_days(Some(review.interval_days), intervals);
            let next_review = match (transitioned, next) {
                (true, Some(next_new)) => Some(
                    insert_review(scope, course_id, &unit_id, user_id, org, next_new, now).await?,
                ),
                _ => None,
            };
            Ok(CompletedUnitReview {
                review,
                suggested_next_interval_days: suggested,
                next_review,
            })
        })
        .await
    }

    /// Deletes the caller's review `review_id` in `course_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if no such review belongs to `user_id` in `course_id`,
    /// and [`StoreError::Database`] if the statement fails.
    pub async fn delete_unit_review(
        &self,
        course_id: &str,
        review_id: &str,
        user_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(review_id) {
            return Err(StoreError::not_found("unit review"));
        }
        self.with_write_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("DELETE FROM unit_reviews WHERE id = ");
            sql.changing_no_access()
                .bind(Id(review_id))
                .push_bind(" AND container_id = ", Id(course_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("unit review"));
            }
            Ok(())
        })
        .await
    }

    /// Lists the calling learner's pending reviews due on or before `today` across live
    /// courses of `workspace_id` in which the caller still holds active membership,
    /// ordered by `scheduled_date ASC, created_at ASC, id ASC`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn list_workspace_today_reviews(
        &self,
        workspace_id: &str,
        user_id: &str,
        today: &str,
    ) -> Result<Vec<TodayReviewItem>, StoreError> {
        self.with_conn(async |scope| {
            workspace_today_reviews_in(scope, workspace_id, user_id, today).await
        })
        .await
    }
}

async fn insert_review(
    scope: &mut Scope<'_>,
    course_id: &str,
    unit_id: &str,
    user_id: &str,
    org: Param,
    new: &NewUnitReview,
    now: i64,
) -> Result<UnitReview, StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO unit_reviews \
         (id, org_id, unit_id, container_id, user_id, scheduled_date, completed_at, \
          interval_days, notified_at, created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&id))
        .push_bind(", ", org)
        .push_bind(", ", Id(unit_id))
        .push_bind(", ", Id(course_id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", new.scheduled_date.as_str())
        .push(", NULL")
        .push_bind(", ", i64::from(new.interval_days))
        .push(", NULL")
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            ") RETURNING id, unit_id, container_id, scheduled_date, completed_at, \
             CAST(interval_days AS BIGINT), created_at, updated_at",
        );
    scope.first(sql).await?.ok_or(StoreError::NoRows)
}

async fn find_live_review_unit(
    scope: &mut Scope<'_>,
    course_id: &str,
    review_id: &str,
    user_id: &str,
    org: Param,
) -> Result<String, StoreError> {
    let mut sql = scope.sql(
        "SELECT ur.unit_id \
         FROM unit_reviews AS ur \
         JOIN blocks AS b ON b.id = ur.unit_id \
         JOIN containers AS c ON c.id = b.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE ur.id = ",
    );
    sql.bind(Id(review_id))
        .push_bind(" AND ur.container_id = ", Id(course_id))
        .push_bind(" AND ur.user_id = ", Id(user_id))
        .push_bind(" AND ur.org_id = ", org.clone())
        .push(" AND b.container_id = ur.container_id")
        .push_bind(" AND b.type = ", BlockType::Unit.as_str())
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("ur", "b"), ("b", "c"), ("c", "w")]));
    scope.one(sql, "unit review").await
}

async fn fetch_review_row(
    scope: &mut Scope<'_>,
    course_id: &str,
    review_id: &str,
    user_id: &str,
    org: Param,
) -> Result<UnitReview, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, unit_id, container_id, scheduled_date, completed_at, \
         CAST(interval_days AS BIGINT), created_at, updated_at \
         FROM unit_reviews \
         WHERE id = ",
    );
    sql.bind(Id(review_id))
        .push_bind(" AND container_id = ", Id(course_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org);
    scope.one(sql, "unit review").await
}

impl FromRow for UnitReview {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(UnitReview {
            id: row.id(0)?,
            unit_id: row.id(1)?,
            container_id: row.id(2)?,
            scheduled_date: row.text(3)?,
            completed_at: row.opt_time(4)?,
            interval_days: positive_u32(row.int(5)?),
            created_at: row.time(6)?,
            updated_at: row.time(7)?,
        })
    }
}

pub(super) fn positive_u32(value: i64) -> u32 {
    u32::try_from(value.max(1)).unwrap_or(u32::MAX)
}
