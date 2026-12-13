//! Public import format, summary, warning, and security-limit types.

mod format;

use std::collections::HashSet;
use std::time::Duration;

use fvoci_model::PROPERTY_NAME_MAX_CHARS;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use format::{ImportFormat, NoteGrouping, ParseImportFormatError};

/// Maximum number of skipped items or warnings kept in [`ImportSummary`] to bound memory
/// and response payload size.
pub const MAX_REPORTED_WARNINGS: usize = 200;

/// Maximum characters stored in an [`ImportWarning::item`] field.
const MAX_WARNING_ITEM_CHARS: usize = 200;

/// Maximum characters stored in an [`ImportWarning::reason`] field.
const MAX_WARNING_REASON_CHARS: usize = 500;

/// Counts of entities created by an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportCounts {
    /// Number of boards created (`ContainerKind::Board`).
    pub boards: usize,
    /// Number of wikis created (`ContainerKind::Wiki`).
    pub wikis: usize,
    /// Number of courses created (`ContainerKind::Course`).
    #[serde(default)]
    pub courses: usize,
    /// Number of journals created (`ContainerKind::Journal`).
    #[serde(default)]
    pub journals: usize,
    /// Number of cards created (`BlockType::Card`).
    pub cards: usize,
    /// Number of wiki pages created (`BlockType::Page`).
    pub pages: usize,
    /// Number of course units created (`BlockType::Unit`).
    #[serde(default)]
    pub units: usize,
    /// Number of entries of a diary export imported: Day One's, several of one day going
    /// into that day's one diary entry (`BlockType::Entry`).
    #[serde(default)]
    pub entries: usize,
    /// Number of journal entries created (`BlockType::JournalEntry`).
    #[serde(default)]
    pub journal_entries: usize,
    /// Number of comments created (`BlockType::Comment`).
    pub comments: usize,
    /// Number of files stored.
    pub files: usize,
    /// Number of the importer's own FSRS flashcards made (an Anki deck).
    #[serde(default)]
    pub flashcards: usize,
    /// Number of the importer's library items added or brought up to date (a bibliography).
    #[serde(default)]
    pub references: usize,
}

/// Stable machine-readable category for a skipped or degraded import item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportWarningCode {
    /// An external Trello attachment URL was preserved as a link without fetching it.
    ExternalAttachmentLinked,
    /// An external Markdown image URL was preserved as a link without fetching it.
    ExternalImageLinked,
    /// A relative asset or page link pointed to a path absent from the bundle.
    MissingLocalAsset,
    /// A closed/archived source list or card was skipped.
    ClosedItemSkipped,
    /// A field or list was truncated to fit server bounds.
    ContentTruncated,
    /// A Markdown construct was degraded to fit the fvoci body allowlist.
    MarkdownDegraded,
    /// An unsupported or duplicate entry in the bundle was skipped.
    UnsupportedEntrySkipped,
    /// A duplicate item (such as a repeated iCalendar `UID`) was skipped.
    DuplicateSkipped,
    /// A source item referenced an unknown list, card, or container ID.
    UnresolvedReference,
    /// A CSV row or companion Markdown file produced a non-fatal notice.
    CsvRowWarning,
}

/// One skipped or degraded item recorded during an import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportWarning {
    /// Machine-readable reason code.
    pub code: ImportWarningCode,
    /// Bounded source path or item label.
    pub item: String,
    /// Short explanation of what happened; empty when [`Self::spreadsheet_warning`] carries
    /// the structured notice.
    pub reason: String,
    /// Structured spreadsheet warning for [`ImportWarningCode::CsvRowWarning`], worded by
    /// the client in the reader's language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub spreadsheet_warning: Option<fvoci_model::SpreadsheetWarning>,
}

/// Result summary returned after a completed import.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    /// Format that was imported.
    pub format: ImportFormat,
    /// Counts of items stored in the workspace.
    pub imported: ImportCounts,
    /// Native archive members left out because they are not in the workspace.
    pub members_left_out: usize,
    /// Identifiers of the newly created containers, in creation order.
    pub container_ids: Vec<String>,
    /// Items skipped during conversion or import.
    pub skipped: Vec<ImportWarning>,
    /// Non-fatal degradation notices (e.g. external URLs kept as links).
    pub warnings: Vec<ImportWarning>,
    /// Number of additional skipped items or warnings omitted past [`MAX_REPORTED_WARNINGS`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub warnings_omitted: usize,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl ImportSummary {
    /// Creates an empty summary for `format`.
    #[must_use]
    pub fn new(format: ImportFormat) -> Self {
        Self {
            format,
            ..Self::default()
        }
    }

    /// Records a skipped item, bounded by [`MAX_REPORTED_WARNINGS`].
    pub fn push_skipped(
        &mut self,
        code: ImportWarningCode,
        item: impl AsRef<str>,
        reason: impl Into<String>,
    ) {
        if self.skipped.len() < MAX_REPORTED_WARNINGS {
            let reason = reason.into();
            self.skipped.push(ImportWarning {
                code,
                item: truncate_chars(item.as_ref(), MAX_WARNING_ITEM_CHARS),
                reason: truncate_chars(&reason, MAX_WARNING_REASON_CHARS),
                spreadsheet_warning: None,
            });
        } else {
            self.warnings_omitted = self.warnings_omitted.saturating_add(1);
        }
    }

    /// Records a non-fatal warning, bounded by [`MAX_REPORTED_WARNINGS`].
    pub fn push_warning(
        &mut self,
        code: ImportWarningCode,
        item: impl AsRef<str>,
        reason: impl Into<String>,
    ) {
        if self.warnings.len() < MAX_REPORTED_WARNINGS {
            let reason = reason.into();
            self.warnings.push(ImportWarning {
                code,
                item: truncate_chars(item.as_ref(), MAX_WARNING_ITEM_CHARS),
                reason: truncate_chars(&reason, MAX_WARNING_REASON_CHARS),
                spreadsheet_warning: None,
            });
        } else {
            self.warnings_omitted = self.warnings_omitted.saturating_add(1);
        }
    }

    /// Records a structured spreadsheet import warning, bounded by
    /// [`MAX_REPORTED_WARNINGS`].
    pub fn push_spreadsheet_warning(
        &mut self,
        item: impl AsRef<str>,
        warning: fvoci_model::SpreadsheetWarning,
    ) {
        if self.warnings.len() < MAX_REPORTED_WARNINGS {
            self.warnings.push(ImportWarning {
                code: ImportWarningCode::CsvRowWarning,
                item: truncate_chars(item.as_ref(), MAX_WARNING_ITEM_CHARS),
                reason: String::new(),
                spreadsheet_warning: Some(warning),
            });
        } else {
            self.warnings_omitted = self.warnings_omitted.saturating_add(1);
        }
    }
}

/// Truncates `text` to at most `max_chars` Unicode scalar values without double allocation.
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    fvoci_model::first_chars(text, max_chars).to_owned()
}

/// Truncates `text` to at most `max_chars` Unicode scalar values, recording a
/// [`ImportWarningCode::ContentTruncated`] warning when characters are dropped.
pub(crate) fn truncate_with_warning(
    text: &str,
    max_chars: usize,
    label: &str,
    summary: &mut ImportSummary,
) -> String {
    if text.chars().count() > max_chars {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            truncate_chars(text, 80),
            format!("{label} truncated to {max_chars} characters"),
        );
        return truncate_chars(text, max_chars);
    }
    text.to_owned()
}

/// Trims and caps a card property name to [`PROPERTY_NAME_MAX_CHARS`], disambiguating
/// collisions introduced by truncation with a bounded `" (N)"` suffix. Returns
/// `(capped_name, was_truncated)`.
pub(crate) fn cap_property_name(raw: &str, seen: &mut HashSet<String>) -> (String, bool) {
    let trimmed = raw.trim();
    let truncated = trimmed.chars().count() > PROPERTY_NAME_MAX_CHARS;
    let base = fvoci_model::first_chars(trimmed, PROPERTY_NAME_MAX_CHARS)
        .trim_end()
        .to_owned();
    if seen.insert(base.clone()) {
        return (base, truncated);
    }
    let mut suffix = 2_usize;
    loop {
        let tag = format!(" ({suffix})");
        let keep = PROPERTY_NAME_MAX_CHARS.saturating_sub(tag.chars().count());
        let prefix = fvoci_model::first_chars(&base, keep).trim_end();
        let candidate = if prefix.is_empty() {
            tag.trim_start().to_owned()
        } else {
            format!("{prefix}{tag}")
        };
        if seen.insert(candidate.clone()) {
            return (candidate, truncated);
        }
        suffix += 1;
    }
}

/// Security and resource bounds enforced while reading and converting external imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleLimits {
    /// Maximum total entries across the outer ZIP and any nested ZIPs (also caps total blocks).
    pub max_entries: u64,
    /// Maximum cumulative decompressed bytes across all entries (1 GiB by default).
    pub max_total_unpacked_bytes: u64,
    /// Maximum decompressed bytes for a single binary attachment/image entry.
    pub max_file_bytes: u64,
    /// Maximum decompressed bytes for a single Markdown or CSV entry.
    pub max_text_entry_bytes: u64,
    /// Maximum byte size of a Trello JSON export file.
    pub max_trello_json_bytes: u64,
    /// Maximum allowed decompressed-to-compressed ratio once past `min_ratio_check_bytes`.
    pub max_compression_ratio: u64,
    /// Minimum decompressed size before the compression ratio ceiling applies.
    pub min_ratio_check_bytes: u64,
    /// Maximum directory segment depth of any normalized bundle path.
    pub max_path_depth: usize,
    /// Maximum total byte length of any normalized bundle path.
    pub max_path_bytes: usize,
    /// Maximum Unicode scalar values in any single path component.
    pub max_entry_name_chars: usize,
    /// Maximum nested ZIP depth (0 = outer ZIP only, 2 = up to two nested ZIP layers).
    pub max_nested_zip_depth: usize,
    /// Maximum total number of nested `.zip` archives unpacked from one bundle.
    pub max_nested_zips: usize,
    /// Maximum decompressed bytes of a single nested ZIP archive.
    pub max_nested_zip_bytes: u64,
    /// Maximum cumulative decompressed bytes across all nested ZIP archives on temp disk.
    pub max_total_nested_zip_bytes: u64,
    /// Maximum nesting depth of `{` and `[` in JSON inputs.
    pub max_json_nesting_depth: usize,
    /// Maximum number of data rows in a single CSV database.
    pub max_csv_rows: usize,
    /// Maximum number of columns in a single CSV database.
    pub max_csv_columns: usize,
    /// Maximum number of lists in a Trello export.
    pub max_trello_lists: usize,
    /// Maximum number of distinct labels (board + inline card labels) in a Trello export.
    pub max_trello_labels: usize,
    /// Maximum number of cards in a Trello export.
    pub max_trello_cards: usize,
    /// Maximum number of comments in a Trello export.
    pub max_trello_comments: usize,
    /// Maximum number of checklists in a Trello export.
    pub max_trello_checklists: usize,
    /// Maximum total checklist items across all checklists in a Trello export.
    pub max_trello_check_items: usize,
    /// Maximum total attachments across all cards in a Trello export.
    pub max_trello_attachments: usize,
    /// Maximum container nesting depth in Markdown inputs (blockquotes, lists).
    pub max_markdown_depth: usize,
    /// Hard wall-clock deadline for scanning, parsing, and converting an external bundle.
    pub parse_timeout: Duration,
}

impl BundleLimits {
    /// Default maximum entries per bundle (`import::MAX_ENTRIES`).
    pub const DEFAULT_MAX_ENTRIES: u64 = super::MAX_ENTRIES;
    /// Default maximum total unpacked bytes (`import::MAX_UNPACKED_BYTES`, 1 GiB).
    pub const DEFAULT_MAX_TOTAL_UNPACKED_BYTES: u64 = super::MAX_UNPACKED_BYTES;
    /// Default maximum single binary file bytes (overridden by organization `largest_file`).
    pub const DEFAULT_MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
    /// Default maximum single Markdown or CSV entry bytes (16 MiB).
    pub const DEFAULT_MAX_TEXT_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
    /// Default maximum Trello JSON size (16 MiB).
    pub const DEFAULT_MAX_TRELLO_JSON_BYTES: u64 = 16 * 1024 * 1024;
    /// Default maximum compression ratio (100:1) to halt zip bombs early.
    pub const DEFAULT_MAX_COMPRESSION_RATIO: u64 = 100;
    /// Minimum unpacked size (64 KiB) before enforcing compression ratio.
    pub const DEFAULT_MIN_RATIO_CHECK_BYTES: u64 = 64 * 1024;
    /// Default maximum path depth inside a ZIP bundle.
    pub const DEFAULT_MAX_PATH_DEPTH: usize = 32;
    /// Default maximum normalized path length in bytes.
    pub const DEFAULT_MAX_PATH_BYTES: usize = 1024;
    /// Default maximum characters per path segment: as many as NTFS takes.
    pub const DEFAULT_MAX_ENTRY_NAME_CHARS: usize = 255;
    /// Default maximum nested ZIP depth (Notion exports wrap content in 1–2 nested ZIPs).
    pub const DEFAULT_MAX_NESTED_ZIP_DEPTH: usize = 2;
    /// Default maximum count of nested ZIP archives unpacked from one bundle.
    pub const DEFAULT_MAX_NESTED_ZIPS: usize = 16;
    /// Default maximum decompressed bytes for a single nested ZIP archive (256 MiB).
    pub const DEFAULT_MAX_NESTED_ZIP_BYTES: u64 = 256 * 1024 * 1024;
    /// Default maximum cumulative decompressed bytes for all nested ZIPs combined (256 MiB).
    pub const DEFAULT_MAX_TOTAL_NESTED_ZIP_BYTES: u64 = 256 * 1024 * 1024;
    /// Default maximum JSON nesting depth.
    pub const DEFAULT_MAX_JSON_NESTING_DEPTH: usize = 64;
    /// Default maximum CSV rows per database.
    pub const DEFAULT_MAX_CSV_ROWS: usize = 5_000;
    /// Default maximum CSV columns per database.
    pub const DEFAULT_MAX_CSV_COLUMNS: usize = 100;
    /// Default maximum Trello lists.
    pub const DEFAULT_MAX_TRELLO_LISTS: usize = 200;
    /// Default maximum Trello labels.
    pub const DEFAULT_MAX_TRELLO_LABELS: usize = 200;
    /// Default maximum Trello cards.
    pub const DEFAULT_MAX_TRELLO_CARDS: usize = 5_000;
    /// Default maximum Trello comments.
    pub const DEFAULT_MAX_TRELLO_COMMENTS: usize = 10_000;
    /// Default maximum Trello checklists.
    pub const DEFAULT_MAX_TRELLO_CHECKLISTS: usize = 5_000;
    /// Default maximum Trello checklist items across all checklists.
    pub const DEFAULT_MAX_TRELLO_CHECK_ITEMS: usize = 50_000;
    /// Default maximum Trello attachments across all cards.
    pub const DEFAULT_MAX_TRELLO_ATTACHMENTS: usize = 10_000;
    /// Default maximum Markdown container nesting depth (leaves room under `BODY_MAX_DEPTH = 60`).
    pub const DEFAULT_MAX_MARKDOWN_DEPTH: usize = 50;
    /// Default parse timeout for scanning and converting an external bundle (60 seconds).
    pub const DEFAULT_PARSE_TIMEOUT: Duration = Duration::from_secs(60);

    /// Builds default limits with `max_file_bytes` clamped to the organization's file limit.
    #[must_use]
    pub const fn for_largest_file(largest_file: u64) -> Self {
        Self {
            max_entries: Self::DEFAULT_MAX_ENTRIES,
            max_total_unpacked_bytes: Self::DEFAULT_MAX_TOTAL_UNPACKED_BYTES,
            max_file_bytes: largest_file,
            max_text_entry_bytes: Self::DEFAULT_MAX_TEXT_ENTRY_BYTES,
            max_trello_json_bytes: Self::DEFAULT_MAX_TRELLO_JSON_BYTES,
            max_compression_ratio: Self::DEFAULT_MAX_COMPRESSION_RATIO,
            min_ratio_check_bytes: Self::DEFAULT_MIN_RATIO_CHECK_BYTES,
            max_path_depth: Self::DEFAULT_MAX_PATH_DEPTH,
            max_path_bytes: Self::DEFAULT_MAX_PATH_BYTES,
            max_entry_name_chars: Self::DEFAULT_MAX_ENTRY_NAME_CHARS,
            max_nested_zip_depth: Self::DEFAULT_MAX_NESTED_ZIP_DEPTH,
            max_nested_zips: Self::DEFAULT_MAX_NESTED_ZIPS,
            max_nested_zip_bytes: Self::DEFAULT_MAX_NESTED_ZIP_BYTES,
            max_total_nested_zip_bytes: Self::DEFAULT_MAX_TOTAL_NESTED_ZIP_BYTES,
            max_json_nesting_depth: Self::DEFAULT_MAX_JSON_NESTING_DEPTH,
            max_csv_rows: Self::DEFAULT_MAX_CSV_ROWS,
            max_csv_columns: Self::DEFAULT_MAX_CSV_COLUMNS,
            max_trello_lists: Self::DEFAULT_MAX_TRELLO_LISTS,
            max_trello_labels: Self::DEFAULT_MAX_TRELLO_LABELS,
            max_trello_cards: Self::DEFAULT_MAX_TRELLO_CARDS,
            max_trello_comments: Self::DEFAULT_MAX_TRELLO_COMMENTS,
            max_trello_checklists: Self::DEFAULT_MAX_TRELLO_CHECKLISTS,
            max_trello_check_items: Self::DEFAULT_MAX_TRELLO_CHECK_ITEMS,
            max_trello_attachments: Self::DEFAULT_MAX_TRELLO_ATTACHMENTS,
            max_markdown_depth: Self::DEFAULT_MAX_MARKDOWN_DEPTH,
            parse_timeout: Self::DEFAULT_PARSE_TIMEOUT,
        }
    }
}

impl Default for BundleLimits {
    fn default() -> Self {
        Self::for_largest_file(Self::DEFAULT_MAX_FILE_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::{PROPERTY_NAME_MAX_CHARS, PropertyType};

    use super::BundleLimits;
    use crate::app::import::notion_csv::parse_notion_csv;

    #[test]
    fn notion_csv_disambiguates_trimmed_truncation_collisions_and_preserves_select_inference() {
        // A 199-char prefix followed by a 201-char header whose 200th char is whitespace
        // trims to the same prefix after capping and must disambiguate cleanly.
        let prefix = "a".repeat(PROPERTY_NAME_MAX_CHARS - 1);
        let spaced_over = format!("{prefix} A");
        let boundary_space = format!("{} bbbb", "c".repeat(PROPERTY_NAME_MAX_CHARS - 5));
        let csv = format!(
            "Name,{prefix},{spaced_over},{boundary_space},{boundary_space}\nTask,v1,v2,v3,v4\n"
        );
        let parsed = parse_notion_csv(&csv, &BundleLimits::default()).expect("csv parses");
        assert_eq!(parsed.card_properties.len(), 4);
        let first = &parsed.card_properties[0].name;
        let second = &parsed.card_properties[1].name;
        assert_eq!(first, &prefix);
        assert_ne!(first, second, "trimmed truncation collision disambiguated");
        assert_eq!(second, second.trim(), "no trailing whitespace: {second:?}");
        assert!(
            second.chars().count() <= PROPERTY_NAME_MAX_CHARS,
            "within bound: {}",
            second.chars().count()
        );
        assert!(second.ends_with(" (2)"), "suffix applied: {second:?}");
        assert_eq!(parsed.truncated_headers.len(), 1);
        let fourth = &parsed.card_properties[3].name;
        assert!(
            !fourth.contains("  ("),
            "no double space before disambiguator: {fourth:?}"
        );
        assert!(fourth.ends_with(" (2)"), "suffix applied: {fourth:?}");

        // Duplicate select-named headers infer Select from the raw header before disambiguation.
        let dup_status = "Name,Status,Status\nTask,Open,Review\n";
        let dup_parsed = parse_notion_csv(dup_status, &BundleLimits::default())
            .expect("duplicate status parses");
        assert_eq!(dup_parsed.card_properties.len(), 2);
        assert_eq!(dup_parsed.card_properties[0].name, "Status");
        assert_eq!(
            dup_parsed.card_properties[0].property_type,
            PropertyType::Select
        );
        assert_eq!(dup_parsed.card_properties[1].name, "Status (2)");
        assert_eq!(
            dup_parsed.card_properties[1].property_type,
            PropertyType::Select
        );
    }
}
