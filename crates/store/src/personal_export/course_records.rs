//! The requesting user's own course records for their download: their attendance at
//! the meetings of a course, their exam scores and their unit notes, each with what
//! names the row it is of: the course's, meeting's or exam's frame, which the download
//! keeps only where the user still reads the course ([`ExportedAttendance::meeting`],
//! [`ExportedExamScore::exam`]).

use serde::Serialize;

use crate::Store;
use crate::db::Id;
use crate::error::StoreError;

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
}

/// The join of a course (`c`) to its workspace (`w`), whose `deleted_at` keeps the rows
/// to live workspaces, as the other study rows are.
const LIVE_COURSE: &str = "JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id";

impl Store {
    /// Reads one keyset-paginated page of the user's own attendance in live courses of
    /// the handle's organization, after the meeting `after_meeting`, by meeting.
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
            let mut sql = scope.sql([
                "SELECT ma.meeting_id, cm.container_id, c.title, cm.title, cm.starts_at, \
                 ma.status, ma.updated_at FROM meeting_attendance AS ma \
                 JOIN course_meetings AS cm ON cm.org_id = ma.org_id AND cm.id = ma.meeting_id \
                 JOIN containers AS c ON c.org_id = cm.org_id AND c.id = cm.container_id ",
                LIVE_COURSE,
                " WHERE w.deleted_at IS NULL AND ma.user_id = ",
            ]);
            sql.bind(Id(user_id));
            if let Some(cursor) = after_meeting {
                sql.push_bind(" AND ma.meeting_id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY ma.meeting_id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedAttendance {
                    meeting_id: row.id(0)?,
                    container_id: row.id(1)?,
                    meeting: Some(MeetingFrame {
                        course_title: row.text(2)?,
                        title: row.text(3)?,
                        starts_at: row.time(4)?,
                    }),
                    status: row.text(5)?,
                    updated_at: row.time(6)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own exam scores in live courses of
    /// the handle's organization, after the exam `after_exam`, by exam.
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
            let mut sql = scope.sql([
                "SELECT es.exam_id, es.container_id, ce.title, ce.exam_date, ce.max_score, \
                 es.score, es.note, es.updated_at FROM exam_scores AS es \
                 JOIN course_exams AS ce ON ce.org_id = es.org_id AND ce.id = es.exam_id \
                 JOIN containers AS c ON c.org_id = es.org_id AND c.id = es.container_id ",
                LIVE_COURSE,
                " WHERE w.deleted_at IS NULL AND es.user_id = ",
            ]);
            sql.bind(Id(user_id));
            if let Some(cursor) = after_exam {
                sql.push_bind(" AND es.exam_id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY es.exam_id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedExamScore {
                    exam_id: row.id(0)?,
                    container_id: row.id(1)?,
                    exam: Some(ExamFrame {
                        exam_title: row.text(2)?,
                        exam_date: row.opt_text(3)?,
                        max_score: row.float(4)?,
                    }),
                    score: row.float(5)?,
                    note: row.text(6)?,
                    updated_at: row.time(7)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Reads one keyset-paginated page of the notes the user wrote on units of live
    /// courses of the handle's organization, after the note `after_id`, by identifier.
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
            let mut sql = scope.sql([
                "SELECT un.id, un.container_id, un.unit_id, un.kind, un.content, \
                 un.created_at, un.updated_at FROM unit_notes AS un \
                 JOIN containers AS c ON c.org_id = un.org_id AND c.id = un.container_id ",
                LIVE_COURSE,
                " WHERE w.deleted_at IS NULL AND un.user_id = ",
            ]);
            sql.bind(Id(user_id));
            if let Some(cursor) = after_id {
                sql.push_bind(" AND un.id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY un.id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedUnitNote {
                    id: row.id(0)?,
                    container_id: row.id(1)?,
                    unit_id: row.id(2)?,
                    kind: row.text(3)?,
                    content: row.text(4)?,
                    created_at: row.time(5)?,
                    updated_at: row.time(6)?,
                });
            }
            Ok(out)
        })
        .await
    }
}
