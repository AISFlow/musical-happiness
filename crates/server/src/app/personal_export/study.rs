//! The member's own study and time data in their download, organization by
//! organization: time entries, unit progress, unit reviews and FSRS cards, and their
//! own course records (attendance, exam scores and unit notes), each a JSON array read a
//! page at a time. The rows are records of the member, so they go in whichever courses
//! they are of; what names a meeting or an exam (the course's title, the meeting's
//! title and time, the exam's title, day and most score) goes with them only where the
//! member still reads that course, and the identifiers alone otherwise.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use super::ExportCounts;
use super::frame::Frame;
use super::json::write_json_array_entry;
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
    /// open; nothing once it was found closed. Gives how many rows it wrote.
    async fn entry<T, F, Fut>(
        &self,
        writer: &mut ArchiveWriter,
        path: &str,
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
            (path, STREAM_PAGE_SIZE),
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
        self.export_org_study_rows(writer, &gate, &prefix, counts)
            .await?;
        if gate.closed() {
            counts.add_partial(prefix);
        }
        Ok(())
    }

    /// Writes the study rows of [`App::export_org_study_data`] into the folder
    /// `prefix` while `gate` is open.
    async fn export_org_study_rows(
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
                &format!("{prefix}/time-entries.json"),
                |cursor| async move {
                    Ok(store
                        .export_user_time_entries_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        counts.unit_progress += gate
            .entry(
                writer,
                &format!("{prefix}/unit-progress.json"),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_progress_page(
                            user_id,
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?)
                },
                |row| row.unit_id.clone(),
            )
            .await?;
        counts.unit_reviews += gate
            .entry(
                writer,
                &format!("{prefix}/unit-reviews.json"),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_reviews_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        counts.fsrs_cards += gate
            .entry(
                writer,
                &format!("{prefix}/fsrs-cards.json"),
                |cursor| async move {
                    Ok(store
                        .export_user_fsrs_cards_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        self.export_org_course_records(writer, gate, prefix, counts)
            .await
    }

    /// Writes the member's own course records of the organization `gate` opens into
    /// the folder `prefix`, and counts them, as [`App::export_org_study_data`] writes
    /// the rest: their attendance at the meetings of its courses, their scores in its
    /// exams with the notes they keep with them, and the notes they wrote on its units.
    /// What names a meeting or an exam goes with its row only where the member still
    /// reads the course ([`App::frame_for`]); nothing another member recorded is in it.
    async fn export_org_course_records(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        prefix: &str,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let user_id = gate.run.user_id();
        let org_app = gate.app;
        let store = org_app.store();
        counts.attendance += gate
            .entry(
                writer,
                &format!("{prefix}/attendance.json"),
                |cursor| async move {
                    let mut rows = store
                        .export_user_attendance_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?;
                    let courses: Vec<String> =
                        rows.iter().map(|row| row.container_id.clone()).collect();
                    let frames =
                        course_frames(org_app, user_id, courses.iter().map(String::as_str)).await?;
                    for row in &mut rows {
                        if frames.get(row.container_id.as_str()) != Some(&Frame::Shown) {
                            row.meeting = None;
                        }
                    }
                    Ok(rows)
                },
                |row| row.meeting_id.clone(),
            )
            .await?;
        counts.exam_scores += gate
            .entry(
                writer,
                &format!("{prefix}/exam-scores.json"),
                |cursor| async move {
                    let mut rows = store
                        .export_user_exam_scores_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?;
                    let courses: Vec<String> =
                        rows.iter().map(|row| row.container_id.clone()).collect();
                    let frames =
                        course_frames(org_app, user_id, courses.iter().map(String::as_str)).await?;
                    for row in &mut rows {
                        if frames.get(row.container_id.as_str()) != Some(&Frame::Shown) {
                            row.exam = None;
                        }
                    }
                    Ok(rows)
                },
                |row| row.exam_id.clone(),
            )
            .await?;
        counts.unit_notes += gate
            .entry(
                writer,
                &format!("{prefix}/unit-notes.json"),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_notes_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.id.clone(),
            )
            .await?;
        Ok(())
    }
}
