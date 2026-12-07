//! Bounded Anki-compatible `.tsv` (tab-separated values) importer and exporter for Q/A and
//! `{{cloze}}` flashcards.
//!
//! Enforces strict byte, row, column, and field bounds, strips raw HTML tags/scripts/styles
//! in a single linear-time pass (preventing XSS and quadratic CPU stalls), formats RFC-4180 /
//! Anki quoted fields with verbatim single backslashes (so LaTeX and paths display cleanly
//! in Anki), applies a lossless apostrophe spreadsheet formula guard on export, and
//! supports optional UTF-8 BOM for Excel and Anki compatibility.

mod parse;
mod quote;
mod sanitize;

use std::fmt::Write as _;

use thiserror::Error;

use self::parse::{TsvDirectives, apply_directive, parse_tsv_row};
use self::quote::{TsvRecord, TsvRecordScanner, write_export_cell};
pub use self::sanitize::{TsvFieldFormat, sanitize_import_field};
use super::cloze::{MAX_CLOZE_INDEX, MIN_CLOZE_INDEX};
use super::{FsrsCardKind, NewFsrsCard};

/// UTF-8 byte order mark (`U+FEFF`).
pub const UTF8_BOM: &str = "\u{FEFF}";

/// Hard upper bound on Anki `.tsv` import size in bytes (2 MiB).
pub const ANKI_TSV_MAX_BYTES: usize = 2 * 1024 * 1024;
/// Hard upper bound on imported data rows and expanded cards per `.tsv` file.
pub const ANKI_TSV_MAX_ROWS: usize = 2_000;
/// Hard upper bound on tab-separated columns per `.tsv` row.
pub const ANKI_TSV_MAX_COLUMNS: usize = 6;
/// Maximum number of warning lines returned by one import.
pub const ANKI_TSV_MAX_WARNINGS: usize = 50;

const ANKI_TSV_HEADER: &str =
    "#separator:tab\n#html:false\n#fvoci-format:v1\n#notetype column:1\n#tags column:5\n";

/// Error returned when an Anki `.tsv` payload violates a hard safety bound or format rule.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AnkiTsvError {
    /// Input exceeds [`ANKI_TSV_MAX_BYTES`].
    #[error("Anki TSV import exceeds the maximum size of {limit} bytes")]
    TooLarge {
        /// Maximum permitted byte length.
        limit: usize,
    },
    /// Input contains more card rows than [`ANKI_TSV_MAX_ROWS`].
    #[error("Anki TSV import exceeds the maximum of {limit} cards")]
    TooManyRows {
        /// Maximum permitted card count.
        limit: usize,
    },
    /// A row has more tab-separated columns than [`ANKI_TSV_MAX_COLUMNS`].
    #[error("line {line} has {columns} columns; at most {limit} are allowed")]
    TooManyColumns {
        /// 1-based line number in the input.
        line: usize,
        /// Observed column count.
        columns: usize,
        /// Maximum permitted column count.
        limit: usize,
    },
    /// Anki `#separator:` header specifies something other than tab.
    #[error("unsupported Anki #separator directive: only tab-separated (.tsv) files are accepted")]
    UnsupportedSeparator,
    /// Input contains disallowed NUL bytes.
    #[error("Anki TSV input must not contain NUL characters")]
    DisallowedControlChars,
}

/// One exportable card record formatted into an Anki `.tsv` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportableFsrsCard<'a> {
    /// Card kind (`qa` or `cloze`).
    pub card_kind: FsrsCardKind,
    /// Card front text (or cloze text).
    pub front: &'a str,
    /// Card back text (or extra cloze notes).
    pub back: &'a str,
    /// Active cloze index (`1..=50`, `1` for Q/A).
    pub cloze_index: i32,
    /// Card tags.
    pub tags: &'a [String],
}

/// Parsed cards and bounded non-fatal warnings from an Anki `.tsv` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAnkiTsv {
    /// Validated cards ready for storage.
    pub cards: Vec<NewFsrsCard>,
    /// Number of skipped malformed/blank rows.
    pub skipped_count: usize,
    /// Human-readable warnings (capped at [`ANKI_TSV_MAX_WARNINGS`]).
    pub warnings: Vec<String>,
}

/// Whether an exported Anki `.tsv` stream begins with a UTF-8 byte order mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsvBom {
    /// Prefix output with `U+FEFF` for Excel and Anki Windows compatibility.
    WithBom,
    /// Omit the byte order mark.
    WithoutBom,
}

/// Parses an Anki-compatible `.tsv` document into validated [`NewFsrsCard`] entries under
/// strict byte, row, column, and field bounds.
///
/// # Errors
///
/// Returns [`AnkiTsvError`] if the payload exceeds byte/row/column limits, declares a
/// non-tab separator, or contains NUL characters.
pub fn parse_anki_tsv(
    raw: &str,
    deck_container_id: Option<&str>,
) -> Result<ParsedAnkiTsv, AnkiTsvError> {
    if raw.len() > ANKI_TSV_MAX_BYTES {
        return Err(AnkiTsvError::TooLarge {
            limit: ANKI_TSV_MAX_BYTES,
        });
    }
    if raw.as_bytes().contains(&0) {
        return Err(AnkiTsvError::DisallowedControlChars);
    }

    let content = raw.strip_prefix(UTF8_BOM).unwrap_or(raw);
    let mut directives = TsvDirectives::default();
    let mut scanner = TsvRecordScanner::new(content);
    let mut cards = Vec::new();
    let mut data_rows = 0_usize;
    let mut skipped_count = 0_usize;
    let mut warnings = Vec::new();

    while let Some(record) = scanner.next_record()? {
        match record {
            TsvRecord::Directive(directive) => apply_directive(&mut directives, directive)?,
            TsvRecord::Row { line_no, cols } => {
                data_rows += 1;
                if data_rows > ANKI_TSV_MAX_ROWS {
                    return Err(AnkiTsvError::TooManyRows {
                        limit: ANKI_TSV_MAX_ROWS,
                    });
                }
                let parsed =
                    parse_tsv_row(&cols, directives, deck_container_id, line_no, &mut warnings);
                if parsed.is_empty() {
                    skipped_count += 1;
                    continue;
                }
                if cards.len().saturating_add(parsed.len()) > ANKI_TSV_MAX_ROWS {
                    return Err(AnkiTsvError::TooManyRows {
                        limit: ANKI_TSV_MAX_ROWS,
                    });
                }
                cards.extend(parsed);
            }
        }
    }

    Ok(ParsedAnkiTsv {
        cards,
        skipped_count,
        warnings,
    })
}

/// Appends the Anki `.tsv` header block (and optional UTF-8 BOM) into `out`.
pub fn write_anki_tsv_header(out: &mut String, bom: TsvBom) {
    if bom == TsvBom::WithBom {
        out.push_str(UTF8_BOM);
    }
    out.push_str(ANKI_TSV_HEADER);
}

/// Appends one RFC-quoted Anki `.tsv` row for `card` into `out`.
pub fn write_anki_tsv_row(out: &mut String, card: &ExportableFsrsCard<'_>) {
    let kind_word = match card.card_kind {
        FsrsCardKind::Qa => "Basic",
        FsrsCardKind::Cloze => "Cloze",
    };
    let cloze_col = card.cloze_index.clamp(MIN_CLOZE_INDEX, MAX_CLOZE_INDEX);
    let joined_tags = card.tags.join(" ");

    out.push_str(kind_word);
    out.push('\t');
    write_export_cell(out, card.front);
    out.push('\t');
    write_export_cell(out, card.back);
    let _ = write!(out, "\t{cloze_col}\t");
    write_export_cell(out, &joined_tags);
    out.push('\n');
}

/// Exports FSRS cards into an Anki-compatible `.tsv` string with optional UTF-8 BOM,
/// RFC-quoting embedded tabs, newlines, or quotes while keeping backslashes verbatim and
/// guarding spreadsheet formula prefixes losslessly.
#[must_use]
pub fn format_anki_tsv(cards: &[ExportableFsrsCard<'_>], bom: TsvBom) -> String {
    let mut out = String::with_capacity(cards.len() * 128 + 128);
    write_anki_tsv_header(&mut out, bom);
    for card in cards {
        write_anki_tsv_row(&mut out, card);
    }
    out
}

#[cfg(test)]
mod tests;
