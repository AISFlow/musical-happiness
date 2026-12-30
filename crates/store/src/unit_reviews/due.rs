//! The reviews that are due and that nobody was told of: found for the housekeeping, and
//! marked as told with the notification of each.

use fvoci_model::{BlockType, ContainerKind, NotificationKind, WorkspaceRole, new_id};

use crate::Store;
use crate::containers::inherited_members_source;
use crate::db::{Id, Time};
use crate::error::StoreError;
use crate::notification_outbox::keep_newest;

/// A pending, un-notified review row inspected by background due-review housekeeping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReviewCandidate {
    /// Review identifier.
    pub id: String,
    /// Organization identifier owning the review.
    pub org_id: String,
    /// Workspace identifier of the course.
    pub workspace_id: String,
    /// Course container identifier.
    pub container_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Learner who owns the review.
    pub user_id: String,
    /// Scheduled calendar date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Creation time in milliseconds since the Unix epoch (used for keyset paging).
    pub created_at: i64,
}

impl Store {
    /// Returns up to `limit` pending, un-notified reviews whose `scheduled_date` is on or
    /// before `max_scheduled_date` for learners who still hold active workspace and course
    /// membership across every organization reachable by this handle (intended for a
    /// system-scoped housekeeping handle).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn due_unnotified_reviews(
        &self,
        max_scheduled_date: &str,
        after: Option<(&str, i64, &str)>,
        limit: i64,
    ) -> Result<Vec<DueReviewCandidate>, StoreError> {
        self.with_conn(async |scope| {
            let inherited = inherited_members_source(scope);
            let mut sql = scope.sql(
                "SELECT ur.id, w.org_id, c.workspace_id, ur.container_id, ur.unit_id, \
                 ur.user_id, ur.scheduled_date, ur.created_at \
                 FROM unit_reviews AS ur \
                 JOIN blocks AS b ON b.id = ur.unit_id \
                 JOIN containers AS c ON c.id = b.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 JOIN users AS u ON u.id = ur.user_id \
                 JOIN workspace_members AS wm \
                   ON wm.workspace_id = w.id AND wm.user_id = ur.user_id \
                 WHERE ur.completed_at IS NULL \
                   AND ur.notified_at IS NULL \
                   AND ur.scheduled_date <= ",
            );
            sql.bind(max_scheduled_date)
                .push(" AND ur.org_id = w.org_id AND b.container_id = ur.container_id")
                .push_bind(" AND b.type = ", BlockType::Unit.as_str())
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push(" AND c.is_template = false")
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(" AND u.deleted_at IS NULL")
                .push(" AND u.erased_at IS NULL")
                .push(" AND u.processing_suspended_at IS NULL")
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
                .push(
                    " AS im WHERE im.container_id = c.id AND im.user_id = ur.user_id \
                     AND im.org_id = w.org_id",
                )
                .push(&scope.same_organization(&[("im", "c")]))
                .push(")))");
            if let Some((date, created_at, id)) = after {
                sql.push_bind(" AND (ur.scheduled_date > ", date)
                    .push_bind(" OR (ur.scheduled_date = ", date)
                    .push_bind(" AND (ur.created_at > ", Time(created_at))
                    .push_bind(" OR (ur.created_at = ", Time(created_at))
                    .push_bind(" AND ur.id > ", Id(id))
                    .push("))))");
            }
            sql.push_bind(
                " ORDER BY ur.scheduled_date ASC, ur.created_at ASC, ur.id ASC LIMIT ",
                limit,
            );
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    Ok(DueReviewCandidate {
                        id: row.id(0)?,
                        org_id: row.id(1)?,
                        workspace_id: row.id(2)?,
                        container_id: row.id(3)?,
                        unit_id: row.id(4)?,
                        user_id: row.id(5)?,
                        scheduled_date: row.text(6)?,
                        created_at: row.time(7)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Atomically marks `candidate` notified at `now` and inserts a single `review_due`
    /// notification addressed strictly to `candidate.user_id`. Returns `false` if the
    /// review was already notified or completed concurrently.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is committed then.
    pub async fn notify_due_review(
        &self,
        candidate: &DueReviewCandidate,
        now: i64,
        most_of_a_person: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut mark = scope.sql("UPDATE unit_reviews SET notified_at = ");
            mark.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE id = ", Id(&candidate.id))
                .push_bind(" AND user_id = ", Id(&candidate.user_id))
                .push_bind(" AND org_id = ", Id(&candidate.org_id))
                .push(" AND completed_at IS NULL AND notified_at IS NULL");
            if scope.execute(mark).await? == 0 {
                return Ok(false);
            }
            let notif_id = new_id();
            let mut insert = scope.sql(
                "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, \
                 block_id, container_id, actor_id, made_by, created_at, updated_at, times, \
                 doers, counted, read_at) VALUES (",
            );
            insert
                .bind(Id(&candidate.user_id))
                .push_bind(", ", Id(&notif_id))
                .push_bind(", ", Id(&candidate.org_id))
                .push_bind(", ", NotificationKind::ReviewDue.as_str())
                .push_bind(", ", Id(&candidate.unit_id))
                .push_bind(", ", Id(&candidate.unit_id))
                .push_bind(", ", Id(&candidate.container_id))
                .push(", NULL, NULL")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(", 1, '[]', '[]', NULL)");
            scope.execute(insert).await?;
            keep_newest(scope, &candidate.user_id, most_of_a_person).await?;
            Ok(true)
        })
        .await
    }
}
