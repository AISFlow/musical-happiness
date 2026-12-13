//! The member's own study and time data in their download, organization by
//! organization: time entries, unit progress, unit reviews and FSRS cards, and their
//! own course records (attendance, exam scores and unit notes), each a JSON array read a
//! page at a time. The rows are records of the member, so they go in whichever courses
//! they are of; what names a meeting or an exam (the course's title, the meeting's
//! title and time, the exam's title, day and most score) goes with them only where the
//! member still reads that course, and the identifiers alone otherwise.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use super::ExportCounts;
use super::frame::Frame;
use super::json::{write_json_array_entry, write_split_json_array_entries};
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

    /// Writes two JSON array entries (`live_path` and lazily `trash_path`) in one
    /// paginated pass while the organization is open; nothing once closed. Returns
    /// `(live_count, trash_count)`.
    async fn split_entry<T, F, Fut>(
        &self,
        writer: &mut ArchiveWriter,
        (live_path, trash_path, spool_dir): (&str, &str, PathBuf),
        mut read: F,
        is_trash: impl FnMut(&T) -> bool,
        cursor_of: impl FnMut(&T) -> String,
    ) -> Result<(u64, u64), AppError>
    where
        T: Serialize,
        F: FnMut(Option<String>) -> Fut,
        Fut: Future<Output = Result<Vec<T>, AppError>>,
    {
        if self.closed() {
            return Ok((0, 0));
        }
        write_split_json_array_entries(
            writer,
            (live_path, trash_path, spool_dir, STREAM_PAGE_SIZE),
            |cursor| {
                let page = read(cursor);
                async move {
                    if !self.open().await? {
                        return Ok(Vec::new());
                    }
                    page.await
                }
            },
            is_trash,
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
        let trash_prefix = format!("trash/{prefix}");
        self.export_org_time_and_cards(writer, &gate, &prefix, counts)
            .await?;
        let (live, trashed) = self
            .export_org_course_records(writer, &gate, (&prefix, &trash_prefix))
            .await?;
        counts.unit_progress += live.unit_progress;
        counts.unit_reviews += live.unit_reviews;
        counts.attendance += live.attendance;
        counts.exam_scores += live.exam_scores;
        counts.unit_notes += live.unit_notes;
        counts.trash.add_course_records((
            trashed.unit_progress,
            trashed.unit_reviews,
            trashed.attendance,
            trashed.exam_scores,
            trashed.unit_notes,
        ));
        if trashed.any() {
            counts.trash.folders.push(trash_prefix.clone());
        }
        if gate.closed() {
            counts.add_partial(prefix);
            if trashed.any() {
                counts.add_partial(trash_prefix);
            }
        }
        Ok(())
    }

    /// Writes the member's time entries and FSRS cards into `prefix` while `gate` is open.
    async fn export_org_time_and_cards(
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
        Ok(())
    }

    /// Writes the member's own course records of the organization `gate` opens in a
    /// single pass per table across live and trashed courses, streaming live rows into
    /// `live_prefix` and lazily spooling trashed rows into `trash_prefix`. What names a
    /// meeting or an exam goes with its row only where the member still reads the live
    /// course ([`App::frame_for`]), never of one in the trash, whose rows are each marked
    /// `inTrash` and whose files are written only where they hold one.
    async fn export_org_course_records(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        (live_prefix, trash_prefix): (&str, &str),
    ) -> Result<(CourseRows, CourseRows), AppError> {
        let user_id = gate.run.user_id();
        let store = gate.app.store();
        let spool_dir = self.exports_dir();
        let mut live = CourseRows::default();
        let mut trashed = CourseRows::default();
        let paths = |file: &str| {
            (
                format!("{live_prefix}/{file}"),
                format!("{trash_prefix}/{file}"),
            )
        };
        let (live_file, trash_file) = paths("unit-progress.json");
        (live.unit_progress, trashed.unit_progress) = gate
            .split_entry(
                writer,
                (&live_file, &trash_file, spool_dir.clone()),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_progress_page(
                            user_id,
                            cursor.as_deref(),
                            STREAM_PAGE_SIZE,
                        )
                        .await?)
                },
                |row| row.in_trash,
                |row| row.unit_id.clone(),
            )
            .await?;
        let (live_file, trash_file) = paths("unit-reviews.json");
        (live.unit_reviews, trashed.unit_reviews) = gate
            .split_entry(
                writer,
                (&live_file, &trash_file, spool_dir.clone()),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_reviews_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.in_trash,
                |row| row.id.clone(),
            )
            .await?;
        let (live_file, trash_file) = paths("unit-notes.json");
        (live.unit_notes, trashed.unit_notes) = gate
            .split_entry(
                writer,
                (&live_file, &trash_file, spool_dir.clone()),
                |cursor| async move {
                    Ok(store
                        .export_user_unit_notes_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?)
                },
                |row| row.in_trash,
                |row| row.id.clone(),
            )
            .await?;
        self.export_org_meeting_records(
            writer,
            gate,
            (live_prefix, trash_prefix, spool_dir),
            (&mut live, &mut trashed),
        )
        .await?;
        Ok((live, trashed))
    }

    /// Writes the member's attendance and exam scores of the organization `gate` opens in
    /// a single pass per table across live and trashed courses, keeping meeting/exam
    /// frames only for live rows whose course the member still reads.
    async fn export_org_meeting_records(
        &self,
        writer: &mut ArchiveWriter,
        gate: &OrgGate<'_>,
        (live_prefix, trash_prefix, spool_dir): (&str, &str, PathBuf),
        (live, trashed): (&mut CourseRows, &mut CourseRows),
    ) -> Result<(), AppError> {
        let user_id = gate.run.user_id();
        let org_app = gate.app;
        let store = org_app.store();
        let paths = |file: &str| {
            (
                format!("{live_prefix}/{file}"),
                format!("{trash_prefix}/{file}"),
            )
        };
        let (live_file, trash_file) = paths("attendance.json");
        (live.attendance, trashed.attendance) = gate
            .split_entry(
                writer,
                (&live_file, &trash_file, spool_dir.clone()),
                |cursor| async move {
                    let mut page = store
                        .export_user_attendance_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?;
                    let live_courses: Vec<String> = page
                        .iter()
                        .filter(|row| !row.in_trash)
                        .map(|row| row.container_id.clone())
                        .collect();
                    if !live_courses.is_empty() {
                        let frames = course_frames(
                            org_app,
                            user_id,
                            live_courses.iter().map(String::as_str),
                        )
                        .await?;
                        for row in &mut page {
                            if !row.in_trash
                                && frames.get(row.container_id.as_str()) != Some(&Frame::Shown)
                            {
                                row.meeting = None;
                            }
                        }
                    }
                    Ok(page)
                },
                |row| row.in_trash,
                |row| row.meeting_id.clone(),
            )
            .await?;
        let (live_file, trash_file) = paths("exam-scores.json");
        (live.exam_scores, trashed.exam_scores) = gate
            .split_entry(
                writer,
                (&live_file, &trash_file, spool_dir),
                |cursor| async move {
                    let mut page = store
                        .export_user_exam_scores_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                        .await?;
                    let live_courses: Vec<String> = page
                        .iter()
                        .filter(|row| !row.in_trash)
                        .map(|row| row.container_id.clone())
                        .collect();
                    if !live_courses.is_empty() {
                        let frames = course_frames(
                            org_app,
                            user_id,
                            live_courses.iter().map(String::as_str),
                        )
                        .await?;
                        for row in &mut page {
                            if !row.in_trash
                                && frames.get(row.container_id.as_str()) != Some(&Frame::Shown)
                            {
                                row.exam = None;
                            }
                        }
                    }
                    Ok(page)
                },
                |row| row.in_trash,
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
