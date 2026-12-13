//! The member's own study and time data in their download, organization by
//! organization: time entries, unit progress, unit reviews and FSRS cards, and their
//! own course records (attendance, exam scores and unit notes), each a JSON array read a
//! page at a time. The rows are records of the member, so they go in whichever courses
//! they are of; what names a meeting or an exam (the course's title, the meeting's
//! title and time, the exam's title, day and most score) goes with them only where the
//! member still reads that course, and the identifiers alone otherwise.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use fvoci_store::personal_export::CourseIn;
use serde::Serialize;

use super::ExportCounts;
use super::frame::Frame;
use super::json::{Begin, write_json_array_entry};
use super::pages::Run;
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// Page size for streaming study/time entries without unbounded memory use.
const STREAM_PAGE_SIZE: i64 = 500;

/// Whether the session still opens an organization to the run: through any of the
/// workspaces of it in the archive ([`Run::lets_in`]), asked before each page. Once
/// it does not, the organization's study data is read no further.
struct OrgGate<'a> {
    run: &'a Run<'a>,
    app: &'a App,
    workspace_ids: &'a [&'a str],
    closed: AtomicBool,
}

impl OrgGate<'_> {
    /// Whether the organization is still open to the run; closed for good the first
    /// time it is not.
    async fn open(&self) -> Result<bool, AppError> {
        if self.closed() {
            return Ok(false);
        }
        for workspace_id in self.workspace_ids {
            if self.run.lets_in(self.app, workspace_id).await? {
                return Ok(true);
            }
        }
        self.closed.store(true, Ordering::Relaxed);
        Ok(false)
    }

    /// Whether the organization was found closed to the run.
    fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Writes the entry `path` as one JSON array of what `read` reads a page at a
    /// time after the cursor `cursor_of` gives, each page while the organization is
    /// open, begun as `begin` says; nothing once it was found closed. Gives how many
    /// rows it wrote.
    async fn entry<T, F, Fut>(
        &self,
        writer: &mut ArchiveWriter,
        (path, begin): (&str, Begin),
        mut read: F,
        cursor_of: impl FnMut(&T) -> String,
    ) -> Result<u64, AppError>
    where
        T: Serialize,
        F: FnMut(Option<String>) -> Fut,
        Fut: Future<Output = Result<Vec<T>, AppError>>,
    {
        if self.closed() {
            return Ok(0);
        }
        write_json_array_entry(
            writer,
            (path, STREAM_PAGE_SIZE, begin),
            |cursor| {
                let page = read(cursor);
                async move {
                    if !self.open().await? {
                        return Ok(Vec::new());
                    }
                    page.await
                }
            },
            cursor_of,
        )
        .await
    }
}

/// Whether the member `user_id` reads each course of `course_ids`, through `app` (their
/// organization, reaching every kind): each asked once.
async fn course_frames<'a>(
    app: &App,
    user_id: &str,
    course_ids: impl Iterator<Item = &'a str>,
) -> Result<HashMap<&'a str, Frame>, AppError> {
    let mut frames = HashMap::new();
    for course_id in course_ids {
        if !frames.contains_key(course_id) {
            frames.insert(course_id, app.frame_for(user_id, course_id).await?);
        }
    }
    Ok(frames)
}

impl App {
    /// Writes the own study data of the member `run` is for, of the organization
    /// `org_id` that `org_app` is scoped to (reaching every kind), into
    /// `study/{org_id}/`, and counts it; a page at a time, each within the run's time
    /// and while the session still lets the member into one of `workspace_ids`, the
    /// workspaces of it in the archive. The rows are the member's own: a workspace they
    /// left is no reason to leave them out while another of the organization lets
    /// them in. Once none does, its study data is written no further, and its folder
    /// is listed as held in part.
    pub(super) async fn export_org_study_data(
        &self,
        writer: &mut ArchiveWriter,
        org_app: &Self,
        (org_id, workspace_ids): (&str, &[&str]),
        run: &Run<'_>,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let gate = OrgGate {
            run,
            app: org_app,
            workspace_ids,
            closed: AtomicBool::new(false),
        };
        if !gate.open().await? {
            return Ok(());
        }
        let prefix = format!("study/{org_id}");
        self.export_org_live_study_rows(writer, &gate, &prefix, counts)
            .await?;
        if gate.closed() {
            counts.add_partial(prefix);
            return Ok(());
        }
        let trash_prefix = format!("trash/{prefix}");
        let trashed = self
            .export_org_course_records(writer, &gate, (&trash_prefix, CourseIn::Trash))
            .await?;
        if trashed.any() {
            counts.trash.folders.push(trash_prefix.clone());
            if gate.closed() {
                counts.add_partial(trash_prefix);
            }
        }
        counts.trash.add_course_records((
            trashed.unit_progress,
            trashed.unit_reviews,
            trashed.attendance,
            trashed.exam_scores,
            trashed.unit_notes,
        ));
        Ok(())
    }

    /// Writes the live study rows of [`App::export_org_study_data`] into `prefix` while
    /// `gate` is open.
    async fn export_org_live_study_rows(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        prefix: &str,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let user_id = gate.run.user_id();
        let store = gate.app.store();
        counts.time_entries += gate
            .entry(
                writer,
                (&format!("{prefix}/time-entries.json"), Begin::Now),
                |cursor| async move {
                    Ok(store
                        .export_user_time_entries_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        counts.fsrs_cards += gate
            .entry(
                writer,
                (&format!("{prefix}/fsrs-cards.json"), Begin::Now),
                |cursor| async move {
                    Ok(store
                        .export_user_fsrs_cards_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        let live = self
            .export_org_course_records(writer, gate, (prefix, CourseIn::Live))
            .await?;
        counts.unit_progress += live.unit_progress;
        counts.unit_reviews += live.unit_reviews;
        counts.attendance += live.attendance;
        counts.exam_scores += live.exam_scores;
        counts.unit_notes += live.unit_notes;
        Ok(())
    }

    /// Writes the member's own course records of the organization `gate` opens, of the
    /// courses `course` says, into the folder `prefix`, as [`App::export_org_study_data`]
    /// writes the rest, and counts them: their progress and reviews of its units, their
    /// attendance at its meetings, their scores in its exams with the notes they keep with
    /// them, and the notes they wrote on its units. What names a meeting or an exam goes
    /// with its row only where the member still reads the live course
    /// ([`App::frame_for`]), never of one in the trash, whose rows are each marked
    /// `inTrash` and whose files are written only where they hold one; nothing another
    /// member recorded is in it.
    async fn export_org_course_records(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        (prefix, course): (&str, CourseIn),
    ) -> Result<CourseRows, AppError> {
        let user_id = gate.run.user_id();
        let org_app = gate.app;
        let store = org_app.store();
        let path = |file: &str| (format!("{prefix}/{file}"), Begin::of(course));
        let mut rows = CourseRows::default();
        let (file, begin) = path("unit-progress.json");
        rows.unit_progress = gate
            .entry(
                writer,
                (&file, begin),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_progress_page(
                            (user_id, course),
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?)
                },
                |row| row.unit_id.clone(),
            )
            .await?;
        let (file, begin) = path("unit-reviews.json");
        rows.unit_reviews = gate
            .entry(
                writer,
                (&file, begin),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_reviews_page(
                            (user_id, course),
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        let (file, begin) = path("unit-notes.json");
        rows.unit_notes = gate
            .entry(
                writer,
                (&file, begin),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_notes_page(
                            (user_id, course),
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        self.export_org_meeting_records(writer, gate, (prefix, course), &mut rows)
            .await?;
        Ok(rows)
    }

    /// Writes the member's attendance and exam scores of the organization `gate` opens,
    /// of the courses `course` says, into the folder `prefix`, as
    /// [`App::export_org_course_records`] writes the rest, and counts them in `rows`:
    /// what names a meeting or an exam only where the member reads the live course.
    async fn export_org_meeting_records(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        (prefix, course): (&str, CourseIn),
        rows: &mut CourseRows,
    ) -> Result<(), AppError> {
        let user_id = gate.run.user_id();
        let org_app = gate.app;
        let store = org_app.store();
        let path = |file: &str| (format!("{prefix}/{file}"), Begin::of(course));
        let (file, begin) = path("attendance.json");
        rows.attendance = gate
            .entry(
                writer,
                (&file, begin),
                |cursor| async move {
                    let mut page = store
                        .export_user_attendance_page(
                            (user_id, course),
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?;
                    if course == CourseIn::Live {
                        let courses: Vec<String> =
                            page.iter().map(|row| row.container_id.clone()).collect();
                        let frames =
                            course_frames(org_app, user_id, courses.iter().map(String::as_str))
                                .await?;
                        for row in &mut page {
                            if frames.get(row.container_id.as_str()) != Some(&Frame::Shown) {
                                row.meeting = None;
                            }
                        }
                    }
                    Ok(page)
                },
                |row| row.meeting_id.clone(),
            )
            .await?;
        let (file, begin) = path("exam-scores.json");
        rows.exam_scores = gate
            .entry(
                writer,
                (&file, begin),
                |cursor| async move {
                    let mut page = store
                        .export_user_exam_scores_page(
                            (user_id, course),
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?;
                    if course == CourseIn::Live {
                        let courses: Vec<String> =
                            page.iter().map(|row| row.container_id.clone()).collect();
                        let frames =
                            course_frames(org_app, user_id, courses.iter().map(String::as_str))
                                .await?;
                        for row in &mut page {
                            if frames.get(row.container_id.as_str()) != Some(&Frame::Shown) {
                                row.exam = None;
                            }
                        }
                    }
                    Ok(page)
                },
                |row| row.exam_id.clone(),
            )
            .await?;
        Ok(())
    }
}

/// How many of each of the member's course records were written of one organization.
#[derive(Debug, Default)]
struct CourseRows {
    unit_progress: u64,
    unit_reviews: u64,
    attendance: u64,
    exam_scores: u64,
    unit_notes: u64,
}

impl CourseRows {
    /// Whether any was written.
    fn any(&self) -> bool {
        self.unit_progress
            + self.unit_reviews
            + self.attendance
            + self.exam_scores
            + self.unit_notes
            > 0
    }
}
