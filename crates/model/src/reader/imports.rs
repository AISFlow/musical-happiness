//! What an import brings into a workspace's reader before anything is fetched: the feeds
//! of an OPML file and the bookmarks of a browser's, Pocket's, Raindrop's or Instapaper's
//! export, read by the server (`fvoci_server::app::import::coldstart`) and kept here as
//! the store takes them. Nothing of them is fetched as they are kept: a feed is read at
//! its first refresh, a page when its snapshot is asked for ([`SnapshotReaderItems`]).

use serde::{Deserialize, Serialize};

use super::NewReaderItem;
use crate::is_id;
use crate::refusal::{RefusalReason, Refusals};

/// The most bookmarks one import keeps; what a file has past them is counted, not kept.
pub const IMPORT_MAX_BOOKMARKS: usize = 5_000;
/// The most items one snapshot request fetches.
pub const SNAPSHOTS_AT_ONCE: usize = 5;

/// A feed of an OPML file, its address read as the reader fetches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedFeed {
    /// The address of the feed, as `first_target` writes it.
    pub feed_url: String,
    /// Its title (at most 300 characters); the address's host where the file names none.
    pub title: String,
    /// The folders it is in, outermost first, as one line of at most 60 characters.
    pub folder: String,
}

/// A bookmark of an export, as the store keeps it: an item clipped from no page yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedBookmark {
    /// The item: its address, title, tags, and in its excerpt and snapshot what the
    /// export noted of it. Its canonical address is empty: no page was read.
    pub item: NewReaderItem,
    /// When it was saved, as the export says; the time of the import where it says none.
    pub saved_at: Option<i64>,
    /// Whether the export marks it a favorite.
    pub is_starred: bool,
    /// Whether the export has it archived, or read.
    pub is_archived: bool,
}

/// What an import kept: new rows, rows the workspace had already, and those past its room.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportKept {
    /// Rows kept anew.
    pub added: u32,
    /// Rows of an address the workspace keeps already, left as they are.
    pub existing: u32,
    /// Rows left out because the workspace had no room for them.
    pub over_limit: u32,
}

/// The body that asks for the snapshots of imported items.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotReaderItems {
    /// The items (1 to 5). An item whose page was read already is answered as it is.
    pub item_ids: Vec<String>,
}

impl SnapshotReaderItems {
    /// The items asked for, each once, in the order asked.
    ///
    /// # Errors
    ///
    /// Refuses `itemIds` that is empty, longer than [`SNAPSHOTS_AT_ONCE`], or names
    /// something that is no identifier.
    pub fn check(&self) -> Result<Vec<String>, Refusals> {
        let mut refused = Refusals::new();
        if self.item_ids.is_empty() {
            refused.refuse("itemIds", RefusalReason::Required, "name at least one item");
        } else if self.item_ids.len() > SNAPSHOTS_AT_ONCE {
            refused.refuse(
                "itemIds",
                RefusalReason::TooLong,
                format!("at most {SNAPSHOTS_AT_ONCE} items at once"),
            );
        } else if !self.item_ids.iter().all(|id| is_id(id)) {
            refused.refuse("itemIds", RefusalReason::Invalid, "each is an identifier");
        }
        refused.into_result()?;
        let mut ids: Vec<String> = Vec::with_capacity(self.item_ids.len());
        for id in &self.item_ids {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        Ok(ids)
    }
}
