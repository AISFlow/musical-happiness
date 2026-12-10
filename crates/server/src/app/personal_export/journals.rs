//! The journals in the member's own download: each live entry a Markdown file of its
//! own, named as a journal's own Markdown export names it (the moment it was recorded,
//! in UTC to the minute, then its title), with its identifier, that moment to the
//! millisecond as the journal keeps it, its tags and who wrote and last changed it in
//! the front matter. A file an entry: an entry is what its writers write, tag and seal
//! one at a time, and the entries are read in the order they were made, so that a day's
//! file would wait for every page.

use fvoci_model::journal::{journal_entry_recorded_at, journal_entry_tags};
use fvoci_model::{Block, BlockType, Container};
use serde_json::Value;

use super::markdown::{MarkdownFile, quoted};
use crate::app::App;
use crate::app::body_markdown::MarkdownReader;
use crate::app::export::{ArchiveWriter, utc};
use crate::app::export_markdown::layout::recorded_stamp;
use crate::error::AppError;

/// The moment `millis` in UTC to the millisecond, as a journal keeps the moment an
/// entry was recorded: `YYYY-MM-DDTHH:MM:SS.mmmZ`.
fn recorded_moment(millis: i64) -> String {
    let second = utc(millis);
    let second = second.strip_suffix('Z').unwrap_or(&second);
    format!("{second}.{:03}Z", millis.rem_euclid(1000))
}

/// The file of the journal entry `entry`.
fn entry_file(entry: &Block) -> MarkdownFile {
    let recorded_at = journal_entry_recorded_at(entry);
    let stamp = recorded_stamp(recorded_at);
    let stem = if entry.title.trim().is_empty() {
        stamp
    } else {
        format!("{stamp}-{}", entry.title)
    };
    MarkdownFile {
        stem,
        front: vec![
            ("id", quoted(&entry.id)),
            ("recordedAt", recorded_moment(recorded_at)),
            ("tags", Value::from(journal_entry_tags(entry)).to_string()),
            ("createdBy", quoted(&entry.created_by)),
            ("modifiedBy", quoted(&entry.modified_by)),
        ],
    }
}

impl App {
    /// Writes the live entries of the journal `container` into the folder `prefix`, a
    /// page at a time, and returns how many it wrote.
    pub(super) async fn archive_journal(
        &self,
        writer: &mut ArchiveWriter,
        reader: MarkdownReader<'_>,
        container: &Container,
        prefix: &str,
    ) -> Result<u64, AppError> {
        self.export_markdown_blocks(
            writer,
            reader,
            container,
            prefix,
            BlockType::JournalEntry,
            |entry| Some(entry_file(entry)),
        )
        .await
    }
}
