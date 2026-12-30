//! Course study meetings (`course_meetings`), shared attendance (`meeting_attendance`),
//! and upcoming-meeting notifications (`meeting_upcoming`).
//!
//! Meetings and attendance stay while a course is in the trash so restoration preserves
//! them, and are removed when the course is permanently purged ([`forget_gone_containers`]).
//! Attendance rows are intentionally kept as tombstones when an account is erased.

mod members;
mod notifications;

#[cfg(feature = "test-util")]
pub(crate) use members::members_of_courses_sql;
pub(crate) use members::{
    push_active_course_members_subquery, require_active_course_member, require_live_course,
};
pub use notifications::{MeetingNotificationPlace, MeetingNotified};
#[cfg(feature = "test-util")]
pub(crate) use notifications::{notify_upcoming, telling_each_sql};

use std::collections::BTreeMap;

use fvoci_model::{
    AttendanceStatus, ContainerKind, CourseMeeting, CourseMeetingChange, MeetingAttendance,
    NotificationKind, OptionalIdChange, ValidatedNewMeeting, is_id, new_id,
};

use crate::Store;
use crate::db::{
    FromRow, Id, LockRank, OptId, OptTime, Param, Row, RowLock, Scope, SqlFragment, Time,
};
use crate::error::StoreError;

/// How many identifiers one batched `IN (...)` statement binds.
const BATCH: usize = 300;

impl Store {
    /// Lists all study meetings of live course `course_id` in chronological order
    /// (`starts_at ASC, id ASC`), each with its attendance records ordered by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn list_course_meetings(
        &self,
        course_id: &str,
    ) -> Result<Vec<CourseMeeting>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql(
                "SELECT m.id, m.container_id, m.title, m.starts_at, m.location, m.unit_ids, \
                 m.presenter_id, m.host_id, m.notes, m.notified_at, m.created_at, m.updated_at \
                 FROM course_meetings AS m \
                 JOIN containers AS c ON c.id = m.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 WHERE m.container_id = ",
            );
            sql.bind(Id(course_id))
                .push_bind(" AND m.org_id = ", org.clone())
                .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
                .push_bind(" AND w.org_id = ", org.clone())
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("m", "c"), ("c", "w")]))
                .push(" ORDER BY m.starts_at ASC, m.id ASC");
            let rows = scope.fetch_all(sql).await?;
            let mut meetings = Vec::with_capacity(rows.len());
            for row in &rows {
                meetings.push(CourseMeeting::from_row(row)?);
            }
            if meetings.is_empty() {
                return Ok(meetings);
            }
            let ids: Vec<&str> = meetings.iter().map(|m| m.id.as_str()).collect();
            let mut by_meeting = fetch_attendance_map(scope, &org, &ids).await?;
            for meeting in &mut meetings {
                if let Some(records) = by_meeting.remove(&meeting.id) {
                    meeting.attendance = records;
                }
            }
            Ok(meetings)
        })
        .await
    }

    /// Creates a new study meeting on live course `course_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course or if an assigned
    /// `presenter_id` / `host_id` is not an active enrolled member of the course, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn create_course_meeting(
        &self,
        course_id: &str,
        new: &ValidatedNewMeeting,
    ) -> Result<CourseMeeting, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            for member_id in [new.presenter_id.as_deref(), new.host_id.as_deref()]
                .into_iter()
                .flatten()
            {
                require_active_course_member(scope, course_id, member_id, org.clone()).await?;
            }
            let id = new_id();
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO course_meetings \
                 (id, org_id, container_id, title, starts_at, location, unit_ids, \
                  presenter_id, host_id, notes, notified_at, created_at, updated_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", org)
                .push_bind(", ", Id(course_id))
                .push_bind(", ", &new.title)
                .push_bind(", ", Time(new.starts_at))
                .push_bind(", ", &new.location)
                .push_bind(", ", Param::jsonb(&new.unit_ids)?)
                .push_bind(", ", OptId(new.presenter_id.as_deref().unwrap_or("")))
                .push_bind(", ", OptId(new.host_id.as_deref().unwrap_or("")))
                .push_bind(", ", &new.notes)
                .push_bind(", ", OptTime(None))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            Ok(CourseMeeting {
                id,
                container_id: course_id.to_owned(),
                title: new.title.clone(),
                starts_at: new.starts_at,
                location: new.location.clone(),
                unit_ids: new.unit_ids.clone(),
                presenter_id: new.presenter_id.clone(),
                host_id: new.host_id.clone(),
                notes: new.notes.clone(),
                notified_at: None,
                created_at: now,
                updated_at: now,
                attendance: Vec::new(),
            })
        })
        .await
    }

    /// Updates fields of a study meeting in live course `course_id` and returns the
    /// updated meeting with its attendance records.
    ///
    /// Resets `notified_at` to `NULL` only when `starts_at` changes to a different time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or meeting does not exist or a newly
    /// assigned `presenter_id` / `host_id` is not an active course member, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn patch_course_meeting(
        &self,
        course_id: &str,
        meeting_id: &str,
        change: &CourseMeetingChange,
    ) -> Result<CourseMeeting, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let existing = fetch_meeting_for_update(scope, course_id, meeting_id, &org).await?;
            for member_id in [&change.presenter_id, &change.host_id] {
                if let OptionalIdChange::Set(uid) = member_id {
                    require_active_course_member(scope, course_id, uid, org.clone()).await?;
                }
            }
            let now = scope.now_millis();
            let title = change.title.as_deref().unwrap_or(&existing.title);
            let starts_at = change.starts_at.unwrap_or(existing.starts_at);
            let location = change.location.as_deref().unwrap_or(&existing.location);
            let unit_ids = change.unit_ids.as_ref().unwrap_or(&existing.unit_ids);
            let presenter_id =
                apply_id_change(existing.presenter_id.as_deref(), &change.presenter_id);
            let host_id = apply_id_change(existing.host_id.as_deref(), &change.host_id);
            let notes = change.notes.as_deref().unwrap_or(&existing.notes);
            let notified_at = if starts_at == existing.starts_at {
                existing.notified_at
            } else {
                None
            };
            let mut sql = scope.sql("UPDATE course_meetings SET title = ");
            sql.changing_no_access()
                .bind(title)
                .push_bind(", starts_at = ", Time(starts_at))
                .push_bind(", location = ", location)
                .push_bind(", unit_ids = ", Param::jsonb(unit_ids)?)
                .push_bind(
                    ", presenter_id = ",
                    OptId(presenter_id.as_deref().unwrap_or("")),
                )
                .push_bind(", host_id = ", OptId(host_id.as_deref().unwrap_or("")))
                .push_bind(", notes = ", notes)
                .push_bind(", notified_at = ", OptTime(notified_at))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(meeting_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            scope.execute(sql).await?;
            let attendance = fetch_attendance_map(scope, &org, &[meeting_id])
                .await?
                .remove(meeting_id)
                .unwrap_or_default();
            Ok(CourseMeeting {
                id: existing.id,
                container_id: existing.container_id,
                title: title.to_owned(),
                starts_at,
                location: location.to_owned(),
                unit_ids: unit_ids.clone(),
                presenter_id,
                host_id,
                notes: notes.to_owned(),
                notified_at,
                created_at: existing.created_at,
                updated_at: now,
                attendance,
            })
        })
        .await
    }

    /// Permanently deletes a study meeting of live course `course_id`, along with its
    /// attendance rows and any `meeting_upcoming` notifications pointing to it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or meeting does not exist, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_course_meeting(
        &self,
        course_id: &str,
        meeting_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(meeting_id) {
            return Err(StoreError::not_found("meeting"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut sql = scope.sql("DELETE FROM course_meetings WHERE id = ");
            sql.changing_no_access()
                .bind(Id(meeting_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("meeting"));
            }
            let mut sql = scope.sql("DELETE FROM meeting_attendance WHERE meeting_id = ");
            sql.changing_no_access()
                .bind(Id(meeting_id))
                .push_bind(" AND org_id = ", org.clone());
            scope.execute(sql).await?;
            let mut sql = scope.sql("DELETE FROM notifications WHERE container_id = ");
            sql.changing_no_access()
                .bind(Id(course_id))
                .push_bind(" AND org_id = ", org)
                .push_bind(" AND block_id = ", Id(meeting_id))
                .push_bind(" AND kind = ", NotificationKind::MeetingUpcoming.as_str());
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Records or updates `user_id`'s attendance on `meeting_id` of live course
    /// `course_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if the course or meeting does not exist or `user_id` is
    /// not an active enrolled member of `course_id`, and [`StoreError::Database`] if a
    /// statement fails.
    pub async fn upsert_meeting_attendance(
        &self,
        course_id: &str,
        meeting_id: &str,
        user_id: &str,
        status: AttendanceStatus,
    ) -> Result<MeetingAttendance, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course(scope, course_id, org.clone()).await?;
            let mut exists = scope.sql("SELECT 1 FROM course_meetings WHERE id = ");
            exists
                .bind(Id(meeting_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND container_id = ", Id(course_id))
                .push_lock(scope.row_lock(LockRank::CourseItem, meeting_id, RowLock::KeyShare));
            if !scope.exists(exists).await? {
                return Err(StoreError::not_found("meeting"));
            }
            require_active_course_member(scope, course_id, user_id, org.clone()).await?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO meeting_attendance (meeting_id, org_id, user_id, status, updated_at) \
                 VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(meeting_id))
                .push_bind(", ", org)
                .push_bind(", ", Id(user_id))
                .push_bind(", ", status.as_str())
                .push_bind(", ", Time(now))
                .push(
                    ") ON CONFLICT (meeting_id, org_id, user_id) \
                     DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at",
                );
            scope.execute(sql).await?;
            Ok(MeetingAttendance {
                user_id: user_id.to_owned(),
                status,
                updated_at: now,
            })
        })
        .await
    }
}

async fn fetch_meeting_for_update(
    scope: &mut Scope<'_>,
    course_id: &str,
    meeting_id: &str,
    org: &Param,
) -> Result<CourseMeeting, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, container_id, title, starts_at, location, unit_ids, presenter_id, \
         host_id, notes, notified_at, created_at, updated_at \
         FROM course_meetings WHERE id = ",
    );
    sql.bind(Id(meeting_id))
        .push_bind(" AND org_id = ", org.clone())
        .push_bind(" AND container_id = ", Id(course_id))
        .push_lock(scope.row_lock(LockRank::CourseItem, meeting_id, RowLock::Update));
    scope.one(sql, "meeting").await
}

async fn fetch_attendance_map(
    scope: &mut Scope<'_>,
    org: &Param,
    meeting_ids: &[&str],
) -> Result<BTreeMap<String, Vec<MeetingAttendance>>, StoreError> {
    let mut map: BTreeMap<String, Vec<MeetingAttendance>> = BTreeMap::new();
    for batch in meeting_ids.chunks(BATCH) {
        let mut sql = scope.sql(
            "SELECT meeting_id, user_id, status, updated_at \
             FROM meeting_attendance WHERE org_id = ",
        );
        sql.bind(org.clone())
            .push(" AND meeting_id IN (")
            .bind_list(batch.iter().map(|id| Id(id)))
            .push(") ORDER BY meeting_id ASC, user_id ASC");
        for row in scope.fetch_all(sql).await? {
            let meeting_id = row.id(0)?;
            let status: AttendanceStatus =
                row.text(2)?
                    .parse()
                    .map_err(
                        |error: fvoci_model::UnknownAttendanceStatus| StoreError::Corrupt {
                            column: "status",
                            reason: error.to_string(),
                        },
                    )?;
            map.entry(meeting_id).or_default().push(MeetingAttendance {
                user_id: row.id(1)?,
                status,
                updated_at: row.time(3)?,
            });
        }
    }
    Ok(map)
}

impl FromRow for CourseMeeting {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let unit_ids: Vec<String> = row.json_as(5, "course_meetings.unit_ids")?;
        let presenter_id = non_empty(row.id(6)?);
        let host_id = non_empty(row.id(7)?);
        Ok(CourseMeeting {
            id: row.id(0)?,
            container_id: row.id(1)?,
            title: row.text(2)?,
            starts_at: row.time(3)?,
            location: row.text(4)?,
            unit_ids,
            presenter_id,
            host_id,
            notes: row.text(8)?,
            notified_at: row.opt_time(9)?,
            created_at: row.time(10)?,
            updated_at: row.time(11)?,
            attendance: Vec::new(),
        })
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn apply_id_change(existing: Option<&str>, change: &OptionalIdChange) -> Option<String> {
    match change {
        OptionalIdChange::Keep => existing.map(str::to_owned),
        OptionalIdChange::Clear => None,
        OptionalIdChange::Set(id) => Some(id.clone()),
    }
}

/// Removes `meeting_attendance` and `course_meetings` rows of courses that are gone for
/// good: neither live in `containers` nor awaiting restore in `deleted_containers`.
pub(crate) async fn forget_gone_containers(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut del_meetings = SqlFragment::of(&["DELETE FROM course_meetings WHERE NOT EXISTS \
         (SELECT 1 FROM containers AS c WHERE c.id = course_meetings.container_id"]);
    del_meetings
        .push_fragment(&scope.same_organization(&[("c", "course_meetings")]))
        .push(
            ") AND NOT EXISTS \
             (SELECT 1 FROM deleted_containers AS d WHERE d.id = course_meetings.container_id",
        )
        .push_fragment(&scope.same_organization(&[("d", "course_meetings")]))
        .push(")");
    let mut sql = scope.sql(&del_meetings);
    sql.changing_no_access();
    scope.execute(sql).await?;

    let mut del_attendance = SqlFragment::of(&["DELETE FROM meeting_attendance WHERE NOT EXISTS \
         (SELECT 1 FROM course_meetings AS m WHERE m.id = meeting_attendance.meeting_id"]);
    del_attendance
        .push_fragment(&scope.same_organization(&[("m", "meeting_attendance")]))
        .push(")");
    let mut sql = scope.sql(&del_attendance);
    sql.changing_no_access();
    scope.execute(sql).await?;
    Ok(())
}
