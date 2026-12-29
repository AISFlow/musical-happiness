//! Telling the members of a course of a meeting that is about to begin, and where a
//! notification of one leads.

use std::collections::BTreeSet;

use fvoci_model::{ContainerKind, NotificationKind, OrgKind, new_id};

use crate::Store;
use crate::db::{Id, OptId, Scope, Time};
use crate::error::StoreError;
use crate::notification_outbox;

use super::BATCH;
use super::members::active_course_member_ids;

/// Maximum notifications kept per recipient, matching `app::notifications::LIMITS`.
const MOST_NOTIFICATIONS_OF_A_PERSON: i64 = 10_000;

/// Location and title of a live course meeting for resolving `meeting_upcoming`
/// notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingNotificationPlace {
    /// Identifier of the meeting.
    pub meeting_id: String,
    /// Current meeting title.
    pub title: String,
    /// Course container identifier.
    pub container_id: String,
    /// Workspace holding the course.
    pub workspace_id: String,
}

/// One recipient notified of an upcoming course meeting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingNotified {
    /// Recipient user identifier.
    pub recipient_id: String,
    /// Organization identifier of the course.
    pub org_id: String,
}

impl Store {
    /// Finds unnotified meetings starting within `[now, now + window_millis]` in live
    /// non-template courses of live shared organizations, marks them notified once
    /// (`notified_at = now`), and inserts one `meeting_upcoming` notification per active
    /// enrolled course member.
    ///
    /// Operates within the handle's tenant scope (called via `App::housekeeping()` to sweep
    /// every organization).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if any statement fails.
    pub async fn notify_upcoming_meetings(
        &self,
        now: i64,
        window_millis: i64,
    ) -> Result<Vec<MeetingNotified>, StoreError> {
        let until = now.saturating_add(window_millis.max(0));
        self.transaction(async |scope| {
            let mut claim = scope.sql("UPDATE course_meetings SET notified_at = ");
            claim
                .changing_no_access()
                .bind(Time(now))
                .push(" WHERE notified_at IS NULL")
                .push_bind(" AND starts_at >= ", Time(now))
                .push_bind(" AND starts_at <= ", Time(until))
                .push(
                    " AND EXISTS (SELECT 1 FROM containers AS c \
                         JOIN workspaces AS w ON w.id = c.workspace_id \
                         JOIN organizations AS o ON o.id = w.org_id \
                         WHERE c.id = course_meetings.container_id",
                )
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push_bind(" AND c.is_template = ", false)
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
                .push(&scope.same_organization(&[("course_meetings", "c"), ("c", "w")]))
                .push(") RETURNING id, org_id, container_id");
            let claimed: Vec<(String, String, String)> = scope
                .fetch_all(claim)
                .await?
                .iter()
                .map(|row| Ok((row.id(0)?, row.id(1)?, row.id(2)?)))
                .collect::<Result<_, StoreError>>()?;
            let mut sent = Vec::new();
            for (meeting_id, org_id, course_id) in claimed {
                let members = active_course_member_ids(scope, &course_id, &org_id).await?;
                for user_id in members {
                    insert_meeting_notification(
                        scope,
                        &org_id,
                        &user_id,
                        &meeting_id,
                        &course_id,
                        now,
                    )
                    .await?;
                    sent.push(MeetingNotified {
                        recipient_id: user_id,
                        org_id: org_id.clone(),
                    });
                }
            }
            Ok(sent)
        })
        .await
    }

    /// Resolves live course meetings among `meeting_ids` visible to this org-scoped
    /// handle, for rendering `meeting_upcoming` notifications.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn meeting_notification_places(
        &self,
        meeting_ids: &[&str],
    ) -> Result<Vec<MeetingNotificationPlace>, StoreError> {
        let ids: BTreeSet<&str> = meeting_ids.iter().copied().collect();
        let ids: Vec<&str> = ids.into_iter().collect();
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut places = Vec::with_capacity(ids.len());
            for batch in ids.chunks(BATCH) {
                let mut sql = scope.sql(
                    "SELECT m.id, m.title, m.container_id, c.workspace_id \
                     FROM course_meetings AS m \
                     JOIN containers AS c ON c.id = m.container_id \
                     JOIN workspaces AS w ON w.id = c.workspace_id \
                     JOIN organizations AS o ON o.id = w.org_id \
                     WHERE c.kind = ",
                );
                sql.bind(ContainerKind::Course.as_str())
                    .push_bind(" AND m.org_id = ", org.clone())
                    .push_bind(" AND w.org_id = ", org.clone())
                    .push_bind(" AND c.is_template = ", false)
                    .push(" AND w.deleted_at IS NULL")
                    .push(" AND o.deleted_at IS NULL")
                    .push(&scope.same_organization(&[("m", "c"), ("c", "w")]))
                    .push(" AND m.id IN (")
                    .bind_list(batch.iter().map(|id| Id(id)))
                    .push(")");
                for row in scope.fetch_all(sql).await? {
                    places.push(MeetingNotificationPlace {
                        meeting_id: row.id(0)?,
                        title: row.text(1)?,
                        container_id: row.id(2)?,
                        workspace_id: row.id(3)?,
                    });
                }
            }
            Ok(places)
        })
        .await
    }
}

async fn insert_meeting_notification(
    scope: &mut Scope<'_>,
    org_id: &str,
    recipient_id: &str,
    meeting_id: &str,
    course_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, \
         block_id, container_id, actor_id, made_by, created_at, updated_at, times, \
         doers, counted, read_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(recipient_id))
        .push_bind(", ", Id(&id))
        .push_bind(", ", Id(org_id))
        .push_bind(", ", NotificationKind::MeetingUpcoming.as_str())
        .push_bind(", ", Id(meeting_id))
        .push_bind(", ", Id(meeting_id))
        .push_bind(", ", Id(course_id))
        .push_bind(", ", OptId(""))
        .push_bind(", ", OptId(""))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(", 1, '[]', '[]', NULL)");
    scope.execute(sql).await?;
    notification_outbox::keep_newest(scope, recipient_id, MOST_NOTIFICATIONS_OF_A_PERSON).await
}
