//! Telling the members of a course of a meeting that is about to begin, and where a
//! notification of one leads.

use std::collections::{BTreeSet, HashSet};

use fvoci_model::{ContainerKind, NotificationKind, OrgKind, new_id};

use crate::Store;
use crate::db::{Id, Ids, Scope, Sql, Time};
use crate::error::StoreError;
use crate::notification_outbox::keep_newest_of_each;

use super::BATCH;
use super::members::{active_members_of_courses, push_members_of_each_claimed};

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
    /// every organization). It takes one statement a batch of meetings (the members of
    /// their courses), of notifications and of people told, not one a member: a course of
    /// many members takes no more statements than its notifications fill batches.
    /// A member is asked for again by the statement that writes their notification: who
    /// left the course since the members were read is told nothing, and is not answered.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if any statement fails.
    pub async fn notify_upcoming_meetings(
        &self,
        now: i64,
        window_millis: i64,
    ) -> Result<Vec<MeetingNotified>, StoreError> {
        self.transaction(async |scope| notify_upcoming(scope, now, window_millis, BATCH).await)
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

/// A meeting claimed by a sweep: its identifier, its organization's and its course's.
struct Claimed {
    id: String,
    org: String,
    course: String,
}

/// A notification a sweep makes: whom it tells, the identifier made for it, and the
/// meeting it tells of.
struct Notice<'a> {
    recipient_id: &'a str,
    id: String,
    meeting: &'a Claimed,
}

/// What [`Store::notify_upcoming_meetings`] does in its transaction, binding at most
/// `batch` rows to a statement. The meetings are claimed in one. Then, a batch of
/// meetings at a time, the members of their courses are read in one and the
/// notifications are made in one a batch of them, so that no more than a batch of them
/// is held before it is written. The people told are left their newest in one a batch
/// of people.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if any statement fails.
pub(crate) async fn notify_upcoming(
    scope: &mut Scope<'_>,
    now: i64,
    window_millis: i64,
    batch: usize,
) -> Result<Vec<MeetingNotified>, StoreError> {
    let batch = batch.max(1);
    let claimed = claim_upcoming(scope, now, now.saturating_add(window_millis.max(0))).await?;
    let mut sent = Vec::new();
    for meetings in claimed.chunks(batch) {
        let mut seen = HashSet::new();
        let courses: Vec<(String, String)> = meetings
            .iter()
            .map(|meeting| (meeting.org.clone(), meeting.course.clone()))
            .filter(|course| seen.insert(course.clone()))
            .collect();
        let members = active_members_of_courses(scope, &courses).await?;
        // A meeting after another as they were claimed, and its members by their
        // identifiers: the identifiers of the notifications are made in that order.
        let mut notices = Vec::with_capacity(batch);
        for meeting in meetings {
            let course = (meeting.org.clone(), meeting.course.clone());
            for user_id in members.get(&course).into_iter().flatten() {
                notices.push(Notice {
                    recipient_id: user_id,
                    id: new_id(),
                    meeting,
                });
                if notices.len() == batch {
                    tell(scope, &mut notices, now, &mut sent).await?;
                }
            }
        }
        tell(scope, &mut notices, now, &mut sent).await?;
    }
    let told: BTreeSet<&str> = sent.iter().map(|one| one.recipient_id.as_str()).collect();
    let told: Vec<&str> = told.into_iter().collect();
    for some in told.chunks(batch) {
        keep_newest_of_each(scope, some, MOST_NOTIFICATIONS_OF_A_PERSON).await?;
    }
    Ok(sent)
}

/// Makes the notifications `notices`, if any, and empties the list: those that were
/// made are added to `sent`, in their order.
async fn tell(
    scope: &mut Scope<'_>,
    notices: &mut Vec<Notice<'_>>,
    now: i64,
    sent: &mut Vec<MeetingNotified>,
) -> Result<(), StoreError> {
    if notices.is_empty() {
        return Ok(());
    }
    let made = insert_meeting_notifications(scope, notices, now).await?;
    for notice in notices.drain(..) {
        if made.contains(&notice.id) {
            sent.push(MeetingNotified {
                recipient_id: notice.recipient_id.to_owned(),
                org_id: notice.meeting.org.clone(),
            });
        }
    }
    Ok(())
}

/// Marks the unnotified meetings that start within `[now, until]` in live non-template
/// courses of live shared organizations as notified at `now`, and answers with them.
async fn claim_upcoming(
    scope: &mut Scope<'_>,
    now: i64,
    until: i64,
) -> Result<Vec<Claimed>, StoreError> {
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
    scope
        .fetch_all(claim)
        .await?
        .iter()
        .map(|row| {
            Ok(Claimed {
                id: row.id(0)?,
                org: row.id(1)?,
                course: row.id(2)?,
            })
        })
        .collect()
}

/// Makes the notifications `notices` in one statement, and answers with the
/// identifiers of those it made.
async fn insert_meeting_notifications(
    scope: &mut Scope<'_>,
    notices: &[Notice<'_>],
    now: i64,
) -> Result<HashSet<String>, StoreError> {
    let sql = telling_sql(scope, notices, now);
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect()
}

/// The statement that makes the notifications `notices`: each of a recipient, by the
/// identifier made for it, of the meeting it tells of, unread and made at `now` by
/// nobody. It asks again of each recipient whether they are an active member of the
/// meeting's course, by the indexes of the members: who left it since the members
/// were read is told nothing. Its rows are the identifiers of the notifications made.
fn telling_sql(scope: &Scope<'_>, notices: &[Notice<'_>], now: i64) -> Sql {
    let recipients: Vec<&str> = notices.iter().map(|notice| notice.recipient_id).collect();
    let ids: Vec<&str> = notices.iter().map(|notice| notice.id.as_str()).collect();
    let of_meeting = |part: fn(&Claimed) -> &str| -> Vec<&str> {
        notices.iter().map(|notice| part(notice.meeting)).collect()
    };
    let mut sql = scope.sql(
        "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, \
         block_id, container_id, actor_id, made_by, created_at, updated_at, times, \
         doers, counted, read_at) \
         SELECT claimed.recipient_id, claimed.id, claimed.org_id, ",
    );
    sql.changing_no_access()
        .bind(NotificationKind::MeetingUpcoming.as_str())
        .push(", claimed.meeting_id, claimed.meeting_id, claimed.course_id, ")
        .push("CAST(NULL AS uuid), CAST(NULL AS uuid), ")
        .bind(Time(now))
        .push_bind("::timestamptz, ", Time(now))
        .push("::timestamptz, 1, '[]'::jsonb, '[]'::jsonb, CAST(NULL AS timestamptz) ")
        .push_bind("FROM unnest(", Ids(&recipients))
        .push_bind("::uuid[], ", Ids(&ids))
        .push_bind("::uuid[], ", Ids(&of_meeting(|meeting| &meeting.org)))
        .push_bind("::uuid[], ", Ids(&of_meeting(|meeting| &meeting.id)))
        .push_bind("::uuid[], ", Ids(&of_meeting(|meeting| &meeting.course)))
        .push(
            "::uuid[]) AS claimed (recipient_id, id, org_id, meeting_id, course_id) \
             WHERE EXISTS (SELECT 1 FROM ",
        );
    push_members_of_each_claimed(scope, &mut sql);
    sql.push(" AS am WHERE am.user_id = claimed.recipient_id) RETURNING id");
    sql
}

/// The statement of a sweep that tells each of `recipients` of a meeting of each of
/// `courses`, pairs of an organization and a course of it, at `now`: of a meeting
/// that is not, by an identifier made here, for the tests that ask how it reads.
#[cfg(feature = "test-util")]
pub(crate) fn telling_each_sql(
    scope: &Scope<'_>,
    courses: &[(String, String)],
    recipients: &[&str],
    now: i64,
) -> Sql {
    let meetings: Vec<Claimed> = courses
        .iter()
        .map(|(org, course)| Claimed {
            id: new_id(),
            org: org.clone(),
            course: course.clone(),
        })
        .collect();
    let notices: Vec<Notice<'_>> = meetings
        .iter()
        .flat_map(|meeting| {
            recipients.iter().map(move |recipient_id| Notice {
                recipient_id,
                id: new_id(),
                meeting,
            })
        })
        .collect();
    telling_sql(scope, &notices, now)
}
