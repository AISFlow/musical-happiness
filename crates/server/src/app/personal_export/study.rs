//! The member's own study and time data in their download, organization by
//! organization: time entries, unit progress, unit reviews and FSRS cards, each a JSON
//! array read a page at a time.

use super::ExportCounts;
use super::json::write_json_array_entry;
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// Page size for streaming study/time entries without unbounded memory use.
pub(super) const STREAM_PAGE_SIZE: i64 = 500;

impl App {
    /// Writes `user_id`'s own study data of the organization `org_app` is scoped to
    /// into `study/{org_id}/`, and counts it.
    pub(super) async fn export_org_study_data(
        &self,
        writer: &mut ArchiveWriter,
        org_app: &Self,
        org_id: &str,
        user_id: &str,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let prefix = format!("study/{org_id}");
        counts.time_entries += write_json_array_entry(
            writer,
            &format!("{prefix}/time-entries.json"),
            |cursor| async move {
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
            &format!("{prefix}/unit-progress.json"),
            |cursor| async move {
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
            &format!("{prefix}/unit-reviews.json"),
            |cursor| async move {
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
            &format!("{prefix}/fsrs-cards.json"),
            |cursor| async move {
                Ok(org_app
                    .store()
                    .export_user_fsrs_cards_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        Ok(())
    }
}
