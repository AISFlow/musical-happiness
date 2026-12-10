//! The pages of bookmarks an import kept without one, fetched when they are asked for,
//! a few at a time, as a clip's page is fetched: within the fetches a user may ask for,
//! through the reader's checks, and kept after what the import noted of each.

use fvoci_model::reader::{NewReaderItem, ReaderItem, ReaderSourceKind};
use fvoci_store::StoreError;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::super::super::reader::PageFetched;
use crate::app::App;
use crate::error::AppError;

/// An item whose snapshot was not made, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSnapshotMissed {
    /// The item.
    pub item_id: String,
    /// Why: `gone` (no such item), `busy` (past the fetches a user may ask for, not
    /// tried), `failed` (the server failed to read it), or what a feed's refresh says (`not_public`, `not_https`, `timeout`, `http_<status>`,
    /// `too_large`, `not_html`, …).
    pub code: String,
}

/// What a request for snapshots did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSnapshots {
    /// The items asked for that are there, as they are after: with their page read, or
    /// as they were where it could not be.
    pub items: Vec<ReaderItem>,
    /// The items whose snapshot was not made, and why.
    pub missed: Vec<ReaderSnapshotMissed>,
}

impl App {
    /// Fetches the pages of items an import kept without one, at most five, each as a
    /// clip is fetched and read, and keeps each after what the import noted of it. An
    /// item whose page was read already is answered as it is, and so is one past the
    /// fetches the user may ask for.
    ///
    /// # Errors
    ///
    /// Returns 429 when the user may ask for no fetch now, and the store's errors.
    pub async fn snapshot_reader_items(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_ids: &[String],
    ) -> Result<ReaderSnapshots, AppError> {
        let store = self.store();
        let mut answer = ReaderSnapshots::default();
        let mut due = Vec::new();
        for item_id in item_ids {
            match store.reader_item_summary(workspace_id, item_id).await {
                Ok(item) if wants_snapshot(&item) => due.push(item),
                Ok(item) => answer.items.push(item),
                Err(StoreError::NotFound(_)) => answer.missed.push(missed(item_id, "gone")),
                Err(error) => return Err(error.into()),
            }
        }
        if due.is_empty() {
            return Ok(answer);
        }
        let allowed = self.allow_fetches(user_id, due.len())?;
        for item in due.split_off(allowed) {
            answer.missed.push(missed(&item.id, "busy"));
            answer.items.push(item);
        }
        let fetches = due.iter().map(|item| self.fetch_article(&item.url));
        let pages = futures_util::future::join_all(fetches).await;
        for (item, page) in due.into_iter().zip(pages) {
            let page = match page_of(&item.id, page) {
                Ok(page) => page,
                Err(code) => {
                    answer.missed.push(missed(&item.id, code));
                    answer.items.push(item);
                    continue;
                }
            };
            let now = self.schedule_now_millis();
            match store
                .save_reader_snapshot(workspace_id, &item.id, &page, now)
                .await
            {
                Ok(item) => answer.items.push(item),
                Err(StoreError::NotFound(_)) => answer.missed.push(missed(&item.id, "gone")),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(answer)
    }
}

/// The page fetched for the item `item_id`, or the code of why it was not read: a page
/// whose task failed is `failed`, and fails that page alone.
fn page_of(
    item_id: &str,
    fetched: Result<PageFetched, AppError>,
) -> Result<NewReaderItem, &'static str> {
    match fetched {
        Ok(PageFetched::Read(page)) => Ok(page),
        Ok(PageFetched::Missed(code)) => Err(code),
        Err(error) => {
            tracing::warn!(item = %item_id, %error, "a snapshot's page was not read");
            Err("failed")
        }
    }
}

/// Whether `item` is one an import kept with no page read: a clip without the address
/// a page names as its own.
fn wants_snapshot(item: &ReaderItem) -> bool {
    item.source_kind == ReaderSourceKind::Clip && item.canonical_url.is_empty()
}

fn missed(item_id: &str, code: &str) -> ReaderSnapshotMissed {
    ReaderSnapshotMissed {
        item_id: item_id.to_owned(),
        code: code.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_whose_task_failed_is_missed_as_failed_and_the_others_are_read() {
        let pages = [
            Err(AppError::internal(
                "the reader's page task failed: panicked",
            )),
            Ok(PageFetched::Missed("timeout")),
            Ok(PageFetched::Read(NewReaderItem::default())),
        ];
        let codes: Vec<_> = pages
            .into_iter()
            .map(|page| page_of("item", page).err())
            .collect();
        assert_eq!(codes, [Some("failed"), Some("timeout"), None]);
    }
}
