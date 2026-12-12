//! The journals in the member's own download: each live entry they wrote a Markdown
//! file of its own, in a journal of a shared workspace too and in one they no longer
//! read, as it is theirs; an entry another member wrote is in no archive but its
//! writer's. A file is named as a journal's own Markdown export names it (the moment it
//! was recorded, in UTC to the minute, then its title as a link may name it), with its
//! identifier, that moment to the millisecond as the journal keeps it, its tags and who
//! wrote and last changed it in the front matter. A file an entry: an entry is what its
//! writers write, tag and seal one at a time, and the entries are read in the order they
//! were made, so that a day's file would wait for every page.

use fvoci_model::journal::{journal_entry_recorded_at, journal_entry_tags};
use fvoci_model::{Block, BlockType};
use fvoci_store::personal_export::ExportedContainer;
use serde_json::Value;

use super::Space;
use super::frame::Frame;
use super::markdown::{MarkdownFile, quoted};
use super::pages::Written;
use crate::app::App;
use crate::app::export::{ArchiveWriter, utc};
use crate::app::export_markdown::layout::journal_entry_stem;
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
    MarkdownFile {
        stem: journal_entry_stem(recorded_at, &entry.title),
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
    /// Writes the live entries the member wrote in the journal `container` into the
    /// folder `prefix`, a page at a time, and returns how many it wrote.
    pub(super) async fn archive_journal(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, frame): (&ExportedContainer, &mut Frame),
        prefix: &str,
    ) -> Result<Written<u64>, AppError> {
        self.export_markdown_blocks(
            writer,
            space,
            (container, frame),
            prefix,
            BlockType::JournalEntry,
            |entry| Some(entry_file(entry)),
        )
        .await
    }
}
