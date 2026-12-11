//! The notes of long-kept note apps and outliners imported as the pages of a wiki:
//! Evernote's `.enex` ([`evernote_enex`]), Google Keep in a Takeout ([`google_keep`]),
//! Bear and Apple Notes ([`bear_apple`]), and Logseq and Roam Research ([`outliners`]).
//!
//! Each reader turns its export into [`Note`]s: a title and Markdown, where the note sits
//! (folders, a journal's day), when it was made and changed, and its tags, with the files
//! of the export it may show ([`resolve::Assets`]). [`pages`] lays the notes out as the
//! tree of one wiki and makes their bodies with the importers' Markdown converter, under
//! the bounds of the import, before anything is stored; the staged wiki is then
//! committed as every external import is (`staged`), its files streamed into blobs and
//! the times the notes came with kept.

mod bear_apple;
mod enex_data;
mod enex_note;
mod evernote_enex;
mod google_keep;
mod html;
mod html_parts;
mod markdown_text;
mod outline;
mod outliners;
mod pages;
#[cfg(test)]
mod reader_tests;
mod resolve;
mod roam;
mod roam_json;
#[cfg(test)]
mod tests;

use std::io::Read as _;
use std::mem::size_of;
use std::path::Path;
use std::time::Instant;

use jiff::civil::Date;

pub(crate) use enex_data::Base64Span;

use super::ImportOptions;
use super::bundle::{BundleEntry, SafeBundle};
use super::bundle_stream::{parse_timeout_error, remaining_timeout};
use super::exports::{ExportFiles, StagedExport};
use super::held::Held;
use super::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, NoteGrouping};
use crate::app::{App, Device};
use crate::error::AppError;
use pages::Grouping;
use resolve::Assets;

/// The most bytes the readers of one export hold at once: the Markdown of its notes, and
/// the outlines of an outliner's pages with each block's own size. The bodies of an import
/// hold a million nodes at most: this is room for that many of a few hundred bytes each.
const MOST_HELD_BYTES: usize = 256 * 1024 * 1024;

/// What an import of notes is asked beyond its format.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteImport {
    /// How the pages are grouped in the wiki.
    pub grouping: NoteGrouping,
    /// The name of the uploaded file, which names the wiki of an `.enex` (an export of
    /// one notebook, named after it). The other exports name their wiki themselves (a
    /// Logseq graph's folder) or after their app.
    pub file_name: Option<String>,
    /// The device the import is asked from: the months of [`NoteGrouping::Month`] are
    /// those of the importer's time zone, which is its own where their settings leave
    /// it to the device.
    pub device: Device,
}

/// One note of an export, before it is a page.
#[derive(Debug, Default)]
struct Note {
    /// The identifier of its page, given before the pages are laid out so that a note
    /// may name another (a block reference of an outliner).
    id: String,
    title: String,
    markdown: String,
    /// The directory of the bundle its relative links and images are read against.
    base_dir: String,
    /// The path of the note in the bundle, which a relative link of another may name.
    path: Option<String>,
    /// The folders it sits in, outermost first: they become pages of the wiki.
    folders: Vec<String>,
    /// The day of a journal's note, which sits under the journals by year and month.
    day: Option<Date>,
    /// When it was made and last changed, in milliseconds since the Unix epoch.
    created: Option<i64>,
    updated: Option<i64>,
    /// Its tags or labels, shown at the top of its page.
    tags: Vec<String>,
    /// The emoji of its page (a pinned note's 📌).
    icon: Option<&'static str>,
    /// Other names `[[links]]` may reach it by.
    aliases: Vec<String>,
}

/// How many bytes the pages of an outliner may be written to, all told, beyond those they
/// were read from: their block references and nesting are written out within it.
const MOST_GROWTH_BYTES: usize = 128 * 1024 * 1024;

/// What a reader read of an export: its notes, the files they may show, and what it
/// skipped or changed on the way.
#[derive(Debug)]
struct Exported {
    /// The title the export gives its wiki, if any (a Logseq graph's folder).
    title: Option<String>,
    notes: Vec<Note>,
    assets: Assets,
    summary: ImportSummary,
    /// How many more bytes its pages may grow by as they are written
    /// ([`MOST_GROWTH_BYTES`] at first).
    growth: usize,
    /// What its notes, and the outlines read on the way to them, hold.
    held: Held,
}

impl Exported {
    fn new(format: ImportFormat) -> Self {
        Self {
            title: None,
            notes: Vec::new(),
            assets: Assets::default(),
            summary: ImportSummary::new(format),
            growth: MOST_GROWTH_BYTES,
            held: Held::new(MOST_HELD_BYTES),
        }
    }

    /// Adds `note`, what it holds taken from [`Exported::held`].
    ///
    /// # Errors
    ///
    /// 413 once the notes of the export hold more than an import may.
    fn push(&mut self, note: Note) -> Result<(), AppError> {
        let bytes = size_of::<Note>() + note.title.len() + note.markdown.len();
        self.held.take(bytes)?;
        self.notes.push(note);
        Ok(())
    }
}

/// Runs `work` off the runtime within what is left of the import's `deadline`. Past it the
/// import fails; `work` is not stopped, so it is bounded itself.
async fn off_runtime<T: Send + 'static>(
    limits: &BundleLimits,
    deadline: Instant,
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let remain = remaining_timeout(deadline, limits.parse_timeout)?;
    let task = tokio::task::spawn_blocking(work);
    tokio::time::timeout(remain, task)
        .await
        .map_err(|_| parse_timeout_error(limits.parse_timeout))?
        .map_err(|error| AppError::internal(format_args!("note import task failed: {error}")))?
}

/// The text of `entry`, a file of the export that may be a note, read within the import's
/// `deadline`; `None` where it can be no note: larger than `limit` bytes, not UTF-8, or
/// holding U+0000. Such a file is passed over, and said so in `summary`, rather than the
/// whole import failed for it.
///
/// # Errors
///
/// Past the deadline, and where the bundle itself cannot be read (a broken entry, one
/// that unpacks past what it said or the bundle's bounds).
async fn note_text(
    bundle: &SafeBundle,
    entry: &BundleEntry,
    limit: u64,
    deadline: Instant,
    summary: &mut ImportSummary,
) -> Result<Option<String>, AppError> {
    let reason = if entry.unpacked_bytes > limit {
        let most = limit.div_ceil(1024 * 1024);
        format!("larger than the {most} MiB a note is read to")
    } else {
        let timeout = bundle.limits().parse_timeout;
        let mut stream = bundle.stream_entry(entry, limit);
        let read = async move {
            let mut bytes = Vec::new();
            while let Some(chunk) = stream.next().await {
                bytes.extend_from_slice(&chunk);
            }
            stream.finish().await.map(|_| bytes)
        };
        let bytes = tokio::time::timeout_at(deadline.into(), read)
            .await
            .map_err(|_| parse_timeout_error(timeout))??;
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => return Ok(Some(text)),
            Ok(_) => "it holds the character U+0000".to_owned(),
            Err(_) => "it is not text in UTF-8".to_owned(),
        }
    };
    let reason = format!("not read as a note: {reason}");
    summary.push_skipped(
        ImportWarningCode::UnsupportedEntrySkipped,
        &entry.path,
        reason,
    );
    Ok(None)
}

impl App {
    /// Imports the notes of an export of `format` (Evernote, Google Keep, Bear, Apple
    /// Notes, Logseq or Roam) at `path` into `workspace_id` on behalf of `modified_by`, as
    /// the pages of one wiki laid out as `notes` asks.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace is outside reach or `modified_by` is not a non-guest
    /// member of it; 400 or 413 if the export is malformed, unsafe (an XML document type
    /// that declares entities, a path that leaves the bundle) or past the bounds of the
    /// import or the wiki; 400 if `format` is not one of notes; and 500 on storage or
    /// database failure. Any error leaves nothing stored.
    pub async fn import_notes(
        &self,
        path: &Path,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
        notes: &NoteImport,
    ) -> Result<ImportSummary, AppError> {
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits::for_largest_file(largest_file);
        let (options, limits) = self
            .import_bounds(workspace_id, modified_by, limits)
            .await?;
        self.import_notes_within(path, format, notes, &options, &limits)
            .await
    }

    /// Imports the notes of `path` as [`App::import_notes`] does, once the importer was
    /// checked and the limits set.
    pub(super) async fn import_notes_within(
        &self,
        path: &Path,
        format: ImportFormat,
        notes: &NoteImport,
        options: &ImportOptions,
        limits: &BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let export = self
            .stage_notes(path, format, notes, options, limits)
            .await?;
        self.commit_staged_export(export, options).await
    }

    /// Stages the notes of `path` as the pages of one wiki, as their import does.
    ///
    /// # Errors
    ///
    /// As [`App::import_notes`], before anything is stored.
    pub(crate) async fn stage_notes(
        &self,
        path: &Path,
        format: ImportFormat,
        notes: &NoteImport,
        options: &ImportOptions,
        limits: &BundleLimits,
    ) -> Result<StagedExport, AppError> {
        let grouping = match notes.grouping {
            NoteGrouping::None => Grouping::None,
            NoteGrouping::Month => Grouping::Month(
                self.user_time_zone(&options.modified_by, &notes.device)
                    .await?,
            ),
        };
        let deadline = Instant::now() + limits.parse_timeout;
        if format == ImportFormat::Evernote {
            let named = notes.file_name.as_deref().map(file_stem);
            let exported = evernote_enex::read_enex(path, limits, deadline).await?;
            let staged = pages::stage(exported, named, grouping, limits, options, deadline).await?;
            let upload = ExportFiles::Upload(path.to_owned());
            return Ok(StagedExport::new(staged, *limits, upload));
        }
        if format == ImportFormat::Roam && !is_zip(path).await? {
            let exported = roam::read_roam_file(path, limits, deadline).await?;
            let staged = pages::stage(exported, None, grouping, limits, options, deadline).await?;
            return Ok(StagedExport::new(staged, *limits, ExportFiles::Nowhere));
        }
        let bundle = SafeBundle::open(path, &self.config().tmp_dir(), *limits).await?;
        let exported = match format {
            ImportFormat::Keep => google_keep::read_keep(&bundle, limits, deadline).await?,
            ImportFormat::Bear | ImportFormat::AppleNotes => {
                bear_apple::read_notes(&bundle, format, limits, deadline).await?
            }
            ImportFormat::Logseq | ImportFormat::Roam => {
                outliners::read_outliner(&bundle, format, limits, deadline).await?
            }
            ImportFormat::Fvoci
            | ImportFormat::Trello
            | ImportFormat::Notion
            | ImportFormat::Obsidian
            | ImportFormat::Ics
            | ImportFormat::Todoist
            | ImportFormat::Ticktick
            | ImportFormat::MsTodo
            | ImportFormat::Dayone
            | ImportFormat::Confluence
            | ImportFormat::Jira
            | ImportFormat::Linear
            | ImportFormat::Github
            | ImportFormat::Asana
            | ImportFormat::Evernote => {
                return Err(AppError::bad_request(format_args!(
                    "import format `{format}` is not one of notes"
                )));
            }
        };
        let staged = pages::stage(exported, None, grouping, limits, options, deadline).await?;
        let files = ExportFiles::Bundle(Box::new(bundle));
        Ok(StagedExport::new(staged, *limits, files))
    }
}

/// The name of an uploaded file without its extension (`Recipes.enex` → `Recipes`).
fn file_stem(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = match last.rsplit_once('.') {
        Some((stem, _)) if !stem.trim().is_empty() => stem,
        _ => last,
    };
    stem.trim().to_owned()
}

/// Whether the file at `path` begins as a ZIP archive does.
async fn is_zip(path: &Path) -> Result<bool, AppError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut head = [0_u8; 4];
        let mut file = std::fs::File::open(&path).map_err(|error| {
            AppError::internal(format_args!("cannot open import file: {error}"))
        })?;
        match file.read_exact(&mut head) {
            Ok(()) => Ok(&head == b"PK\x03\x04"),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
            Err(error) => Err(AppError::internal(format_args!(
                "cannot read import file: {error}"
            ))),
        }
    })
    .await
    .map_err(|error| AppError::internal(format_args!("import file read task failed: {error}")))?
}

/// The default title of the wiki of an import of `format`.
const fn default_title(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Evernote => "Evernote",
        ImportFormat::Keep => "Google Keep",
        ImportFormat::Bear => "Bear",
        ImportFormat::AppleNotes => "Apple Notes",
        ImportFormat::Logseq => "Logseq",
        ImportFormat::Roam => "Roam Research",
        ImportFormat::Fvoci
        | ImportFormat::Trello
        | ImportFormat::Notion
        | ImportFormat::Obsidian
        | ImportFormat::Ics
        | ImportFormat::Todoist
        | ImportFormat::Ticktick
        | ImportFormat::MsTodo
        | ImportFormat::Dayone
        | ImportFormat::Confluence
        | ImportFormat::Jira
        | ImportFormat::Linear
        | ImportFormat::Github
        | ImportFormat::Asana => "Notes",
    }
}
