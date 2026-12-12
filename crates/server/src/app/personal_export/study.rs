//! The member's own study and time data in their download, organization by
//! organization: time entries, unit progress, unit reviews and FSRS cards, and their
//! own course records (attendance, exam scores and unit notes), each a JSON array read a
//! page at a time.

use super::ExportCounts;
use super::json::write_json_array_entry;
use super::pages::Run;
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// Page size for streaming study/time entries without unbounded memory use.
const STREAM_PAGE_SIZE: i64 = 500;

impl App {
    /// Writes the own study data of the member `run` is for, of the organization
    /// `org_id` that `org_app` is scoped to, into `study/{org_id}/`, and counts it; a
    /// page at a time, each within the run's time and while the session still lets the
    /// member into `workspace_id`, a workspace of it ([`Run::lets_in`]). The rows are
    /// the member's own: a workspace they left is no reason to leave them out.
    pub(super) async fn export_org_study_data(
        &self,
        writer: &mut ArchiveWriter,
        org_app: &Self,
        (org_id, workspace_id): (&str, &str),
        run: &Run<'_>,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let user_id = run.user_id();
        let prefix = format!("study/{org_id}");
        counts.time_entries += write_json_array_entry(
            writer,
            (&format!("{prefix}/time-entries.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_time_entries_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        counts.unit_progress += write_json_array_entry(
            writer,
            (&format!("{prefix}/unit-progress.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_unit_progress_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.unit_id.clone(),
        )
        .await?;
        counts.unit_reviews += write_json_array_entry(
            writer,
            (&format!("{prefix}/unit-reviews.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_unit_reviews_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        counts.fsrs_cards += write_json_array_entry(
            writer,
            (&format!("{prefix}/fsrs-cards.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_fsrs_cards_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        self.export_org_course_records(writer, org_app, (&prefix, workspace_id), run, counts)
            .await
    }

    /// Writes the member's own course records of the organization `org_app` is scoped
    /// to into the folder `prefix`, and counts them, as [`App::export_org_study_data`]
    /// writes the rest: their attendance at the meetings of its courses, their scores in
    /// its exams with the notes they keep with them, and the notes they wrote on its
    /// units. Each row names what it is of (the meeting's title and time, the exam's
    /// title, day and most score); nothing another member recorded is in it.
    async fn export_org_course_records(
        &self,
        writer: &mut ArchiveWriter,
        org_app: &Self,
        (prefix, workspace_id): (&str, &str),
        run: &Run<'_>,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let user_id = run.user_id();
        counts.attendance += write_json_array_entry(
            writer,
            (&format!("{prefix}/attendance.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_attendance_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.meeting_id.clone(),
        )
        .await?;
        counts.exam_scores += write_json_array_entry(
            writer,
            (&format!("{prefix}/exam-scores.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_exam_scores_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.exam_id.clone(),
        )
        .await?;
        counts.unit_notes += write_json_array_entry(
            writer,
            (&format!("{prefix}/unit-notes.json"), STREAM_PAGE_SIZE),
            |cursor| async move {
                run.lets_in(org_app, workspace_id).await?;
                Ok(org_app
                    .store()
                    .export_user_unit_notes_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        Ok(())
    }
}
