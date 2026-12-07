//! The rows of the reader as the model has them.

use fvoci_model::reader::{
    FeedState, HighlightColor, ReaderCounts, ReaderFeed, ReaderHighlight, ReaderItem,
    ReaderSourceKind,
};

use crate::db::{FromRow, Row};
use crate::error::StoreError;

/// The columns of a feed `rf`, as [`ReaderFeed`] and [`FeedState`] read them.
pub(super) const FEED_COLUMNS: &str = "\
    rf.id, rf.workspace_id, rf.created_by, rf.title, rf.feed_url, rf.site_url, rf.folder, \
    rf.last_fetched_at, rf.last_error, \
    (SELECT COUNT(*) FROM reader_items AS ri \
     WHERE ri.org_id = rf.org_id AND ri.feed_id = rf.id \
       AND NOT ri.is_read AND NOT ri.is_archived), \
    rf.created_at, rf.updated_at, rf.etag, rf.last_modified";

/// The counts of a workspace's items, as [`ReaderCounts`] reads them.
pub(super) const COUNT_COLUMNS: &str = "\
    COUNT(*) FILTER (WHERE NOT is_archived AND NOT is_read), \
    COUNT(*) FILTER (WHERE NOT is_archived), \
    COUNT(*) FILTER (WHERE is_starred), \
    COUNT(*) FILTER (WHERE is_archived), \
    COUNT(*)";

impl FromRow for ReaderFeed {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            created_by: row.opt_id(2)?,
            title: row.text(3)?,
            feed_url: row.text(4)?,
            site_url: row.text(5)?,
            folder: row.text(6)?,
            last_fetched_at: row.opt_time(7)?,
            last_error: row.text(8)?,
            unread_count: count(row, 9)?,
            created_at: row.time(10)?,
            updated_at: row.time(11)?,
        })
    }
}

impl FromRow for FeedState {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            feed: ReaderFeed::from_row(row)?,
            etag: row.text(12)?,
            last_modified: row.text(13)?,
        })
    }
}

impl FromRow for ReaderCounts {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            inbox_unread: count(row, 0)?,
            inbox: count(row, 1)?,
            starred: count(row, 2)?,
            archived: count(row, 3)?,
            total: count(row, 4)?,
        })
    }
}

impl FromRow for ReaderItem {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let source_kind = row
            .text(4)?
            .parse::<ReaderSourceKind>()
            .map_err(|error| corrupt("reader_items.source_kind", &error))?;
        let tags_json = row.json(16, "reader_items.tags_json")?;
        let tags: Vec<String> = serde_json::from_value(tags_json)
            .map_err(|error| corrupt("reader_items.tags_json", &error))?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            feed_id: row.opt_id(2)?,
            saved_by: row.opt_id(3)?,
            source_kind,
            url: row.text(5)?,
            canonical_url: row.text(6)?,
            title: row.text(7)?,
            site_name: row.text(8)?,
            author: row.text(9)?,
            excerpt: row.text(10)?,
            reading_minutes: u32::try_from(row.int(11)?)
                .map_err(|error| corrupt("reader_items.reading_minutes", &error))?,
            published_at: row.opt_time(12)?,
            is_read: row.bool(13)?,
            is_starred: row.bool(14)?,
            is_archived: row.bool(15)?,
            tags,
            highlight_count: count(row, 17)?,
            created_at: row.time(18)?,
            updated_at: row.time(19)?,
        })
    }
}

impl FromRow for ReaderHighlight {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let color = row
            .text(6)?
            .parse::<HighlightColor>()
            .map_err(|error| corrupt("reader_highlights.color", &error))?;
        Ok(Self {
            id: row.id(0)?,
            item_id: row.id(1)?,
            created_by: row.id(2)?,
            mine: row.bool(3)?,
            quote_text: row.text(4)?,
            note: row.text(5)?,
            color,
            start_offset: offset(row, 7)?,
            end_offset: offset(row, 8)?,
            fsrs_card_id: row.opt_id(9)?,
            created_at: row.time(10)?,
            updated_at: row.time(11)?,
        })
    }
}

/// A count at `index`, which is never negative.
fn count(row: &Row, index: usize) -> Result<u64, StoreError> {
    u64::try_from(row.int(index)?).map_err(|error| corrupt("reader count", &error))
}

/// An offset of a highlight at `index`, which the schema holds to `0..=100000`.
fn offset(row: &Row, index: usize) -> Result<u32, StoreError> {
    u32::try_from(row.int(index)?).map_err(|error| corrupt("reader_highlights offset", &error))
}

fn corrupt(column: &'static str, error: &impl std::fmt::Display) -> StoreError {
    StoreError::Corrupt {
        column,
        reason: error.to_string(),
    }
}
