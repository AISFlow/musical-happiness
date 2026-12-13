//! The requesting user's own course records for their download: their progress and
//! reviews of the units of a course, their attendance at its meetings, their exam
//! scores and their unit notes, each with what names the row it is of: the course's,
//! meeting's or exam's frame, which the download keeps only where the user still reads
//! the live course ([`ExportedAttendance::meeting`], [`ExportedExamScore::exam`]). Each
//! read walks live (`containers`) and trashed (`deleted_containers`) courses in a single
//! pass ordered by row identifier so a course moved between live and trash mid-export
//! cannot duplicate or omit rows; rows of trashed courses are marked `in_trash` and carry
//! identifiers alone.

use serde::Serialize;

use super::require_id;
use crate::Store;
use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// Builds the single-pass `SELECT` reading `from`, joining its course whether live
/// (`containers` as `lc`) or in the trash (`deleted_containers` as `dc`), and keeping
/// only rows in live workspaces (`w.deleted_at IS NULL`); ends where the row's user is
/// compared. Rows whose course has been purged match neither `lc` nor `dc` and are
/// excluded by the inner join to `workspaces`.
fn course_sql(
    scope: &Scope<'_>,
    select: &[&'static str],
    [from, org_col, container_col]: [&'static str; 3],
) -> Sql {
    let mut text = select.to_vec();
    text.extend([
        " FROM ",
        from,
        " LEFT JOIN containers AS lc ON lc.org_id = ",
        org_col,
        " AND lc.id = ",
        container_col,
        " LEFT JOIN deleted_containers AS dc ON dc.org_id = ",
        org_col,
        " AND dc.id = ",
        container_col,
        " JOIN workspaces AS w \
         ON w.org_id = COALESCE(lc.org_id, dc.org_id) \
         AND w.id = COALESCE(lc.workspace_id, dc.workspace_id) \
         WHERE w.deleted_at IS NULL AND ",
    ]);
    scope.sql(text.as_slice())
}

/// Binds the user `user_id` (the statement ends at its column), the rows past `after`
/// by the identifier `key` and at most `limit` of them (`1..=500`), in that order.
fn page(
    sql: &mut Sql,
    user_id: &str,
    (key, after): (&'static str, Option<&str>),
    limit: i64,
) -> Result<(), StoreError> {
    require_id(user_id)?;
    sql.bind(Id(user_id));
    if let Some(after) = after {
        require_id(after)?;
        sql.push_bind([" AND ", key, " > "], Id(after));
    }
    sql.push_bind([" ORDER BY ", key, " ASC LIMIT "], limit.clamp(1, 500));
    Ok(())
}

/// Portable JSON row for one user-owned course unit progress entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedUnitProgress {
    /// Course container identifier.
    pub container_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Completion timestamp, if completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// Personal planned date, if set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_date: Option<String>,
    /// Last recorded position string.
    pub last_position: String,
    /// Updated timestamp in milliseconds since Unix epoch.
    pub updated_at: i64,
    /// Whether the row is of a course in the trash; written only where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_trash: bool,
}

/// Portable JSON row for one user-owned spaced-repetition review entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedUnitReview {
    /// Review identifier.
    pub id: String,
    /// Course container identifier.
    pub container_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Scheduled review date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Interval in days.
    pub interval_days: i64,
    /// Completion timestamp, if completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// Created timestamp in milliseconds since Unix epoch.
    pub created_at: i64,
    /// Whether the row is of a course in the trash; written only where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_trash: bool,
}

/// The user's attendance at one meeting of a course.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedAttendance {
    /// The meeting.
    pub meeting_id: String,
    /// The course the meeting is of.
    pub container_id: String,
    /// What names the meeting, the course's: none where the user no longer reads it.
    #[serde(flatten)]
    pub meeting: Option<MeetingFrame>,
    /// What was recorded of the user (`present`, `late`, `absent`, `excused`).
    pub status: String,
    /// When it was recorded, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Whether the row is of a course in the trash; written only where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_trash: bool,
}

/// What names a meeting in an attendance row: the course's and the meeting's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingFrame {
    /// The course's title.
    pub course_title: String,
    /// The meeting's title.
    pub title: String,
    /// When the meeting starts, in milliseconds since the Unix epoch.
    pub starts_at: i64,
}

/// What names an exam in a score row: the exam's, as its course has it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamFrame {
    /// The exam's title.
    pub exam_title: String,
    /// The exam's day (`YYYY-MM-DD`), if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exam_date: Option<String>,
    /// The most the exam scores.
    pub max_score: f64,
}

/// The user's score in one exam of a course, with the note they keep with it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedExamScore {
    /// The exam.
    pub exam_id: String,
    /// The course the exam is of.
    pub container_id: String,
    /// What names the exam: none where the user no longer reads its course.
    #[serde(flatten)]
    pub exam: Option<ExamFrame>,
    /// The user's score.
    pub score: f64,
    /// The user's note.
    pub note: String,
    /// When the score was last written, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Whether the row is of a course in the trash; written only where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_trash: bool,
}

/// One note the user wrote on a unit of a course.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedUnitNote {
    /// The note.
    pub id: String,
    /// The course.
    pub container_id: String,
    /// The unit.
    pub unit_id: String,
    /// Its kind (`question`, `mistake`, `review`).
    pub kind: String,
    /// What the user wrote.
    pub content: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Whether the row is of a course in the trash; written only where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_trash: bool,
}

impl Store {
    /// Reads one keyset-paginated page of the user's own `unit_progress` rows across live
    /// and trashed courses of the handle's organization, after the unit `after_unit_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_unit_progress_page(
        &self,
        user_id: &str,
        after_unit_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedUnitProgress>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = course_sql(
                scope,
                &[
                    "SELECT up.container_id, up.unit_id, up.completed_at, up.planned_date, \
                     up.last_position, up.updated_at, lc.id IS NULL",
                ],
                ["unit_progress AS up", "up.org_id", "up.container_id"],
            );
            sql.push("up.user_id = ");
            page(&mut sql, user_id, ("up.unit_id", after_unit_id), limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    Ok(ExportedUnitProgress {
                        container_id: row.id(0)?,
                        unit_id: row.id(1)?,
                        completed_at: row.opt_time(2)?,
                        planned_date: row.opt_text(3)?,
                        last_position: row.opt_text(4)?.unwrap_or_default(),
                        updated_at: row.time(5)?,
                        in_trash: row.bool(6)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own `unit_reviews` across live and
    /// trashed courses of the handle's organization, after the review `after_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_unit_reviews_page(
        &self,
        user_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedUnitReview>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = course_sql(
                scope,
                &[
                    "SELECT ur.id, ur.container_id, ur.unit_id, ur.scheduled_date, \
                     ur.interval_days::bigint, ur.completed_at, ur.created_at, lc.id IS NULL",
                ],
                ["unit_reviews AS ur", "ur.org_id", "ur.container_id"],
            );
            sql.push("ur.user_id = ");
            page(&mut sql, user_id, ("ur.id", after_id), limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    Ok(ExportedUnitReview {
                        id: row.id(0)?,
                        container_id: row.id(1)?,
                        unit_id: row.id(2)?,
                        scheduled_date: row.text(3)?,
                        interval_days: row.int(4)?,
                        completed_at: row.opt_time(5)?,
                        created_at: row.time(6)?,
                        in_trash: row.bool(7)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own attendance across live and
    /// trashed courses of the handle's organization, after the meeting `after_meeting`,
    /// by meeting: with what names the meeting only when the course is live.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_attendance_page(
        &self,
        user_id: &str,
        after_meeting: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedAttendance>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = course_sql(
                scope,
                &[
                    "SELECT ma.meeting_id, cm.container_id, cm.title, cm.starts_at, ma.status, \
                     ma.updated_at, lc.title, lc.id IS NULL",
                ],
                [
                    "meeting_attendance AS ma JOIN course_meetings AS cm \
                     ON cm.org_id = ma.org_id AND cm.id = ma.meeting_id",
                    "cm.org_id",
                    "cm.container_id",
                ],
            );
            sql.push("ma.user_id = ");
            page(&mut sql, user_id, ("ma.meeting_id", after_meeting), limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    let in_trash = row.bool(7)?;
                    Ok(ExportedAttendance {
                        meeting_id: row.id(0)?,
                        container_id: row.id(1)?,
                        meeting: (!in_trash).then(|| meeting_frame(row)).transpose()?,
                        status: row.text(4)?,
                        updated_at: row.time(5)?,
                        in_trash,
                    })
                })
                .collect()
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own exam scores across live and
    /// trashed courses of the handle's organization, after the exam `after_exam`, by
    /// exam: with what names the exam only when the course is live.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_exam_scores_page(
        &self,
        user_id: &str,
        after_exam: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedExamScore>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = course_sql(
                scope,
                &[
                    "SELECT es.exam_id, es.container_id, es.score, es.note, es.updated_at, \
                     ce.title, ce.exam_date, ce.max_score, lc.id IS NULL",
                ],
                [
                    "exam_scores AS es JOIN course_exams AS ce \
                     ON ce.org_id = es.org_id AND ce.id = es.exam_id",
                    "es.org_id",
                    "es.container_id",
                ],
            );
            sql.push("es.user_id = ");
            page(&mut sql, user_id, ("es.exam_id", after_exam), limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    let in_trash = row.bool(8)?;
                    let exam = if in_trash {
                        None
                    } else {
                        Some(ExamFrame {
                            exam_title: row.text(5)?,
                            exam_date: row.opt_text(6)?,
                            max_score: row.float(7)?,
                        })
                    };
                    Ok(ExportedExamScore {
                        exam_id: row.id(0)?,
                        container_id: row.id(1)?,
                        exam,
                        score: row.float(2)?,
                        note: row.text(3)?,
                        updated_at: row.time(4)?,
                        in_trash,
                    })
                })
                .collect()
        })
        .await
    }

    /// Reads one keyset-paginated page of the notes the user wrote on units across live
    /// and trashed courses of the handle's organization, after the note `after_id`, by
    /// identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_unit_notes_page(
        &self,
        user_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedUnitNote>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = course_sql(
                scope,
                &[
                    "SELECT un.id, un.container_id, un.unit_id, un.kind, un.content, \
                     un.created_at, un.updated_at, lc.id IS NULL",
                ],
                ["unit_notes AS un", "un.org_id", "un.container_id"],
            );
            sql.push("un.user_id = ");
            page(&mut sql, user_id, ("un.id", after_id), limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    Ok(ExportedUnitNote {
                        id: row.id(0)?,
                        container_id: row.id(1)?,
                        unit_id: row.id(2)?,
                        kind: row.text(3)?,
                        content: row.text(4)?,
                        created_at: row.time(5)?,
                        updated_at: row.time(6)?,
                        in_trash: row.bool(7)?,
                    })
                })
                .collect()
        })
        .await
    }
}

/// What names the meeting of an attendance row of a live course: its title and start
/// (columns 2 and 3), and its course's title (column 6).
fn meeting_frame(row: &Row) -> Result<MeetingFrame, StoreError> {
    Ok(MeetingFrame {
        course_title: row.text(6)?,
        title: row.text(2)?,
        starts_at: row.time(3)?,
    })
}
