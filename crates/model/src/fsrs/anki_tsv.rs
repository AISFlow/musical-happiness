//! Bounded Anki-compatible `.tsv` (tab-separated values) importer and exporter for Q/A and
//! `{{cloze}}` flashcards.
//!
//! Enforces strict byte, row, column, and field bounds, strips raw HTML tags/scripts/styles
//! in a single state-machine pass (preventing XSS on import render), guards spreadsheet
//! formula prefixes on export via [`crate::csv_cell::guarded_csv_text`], and supports
//! optional UTF-8 BOM for Excel and Anki compatibility.

mod sanitize;

use std::fmt::Write as _;

use thiserror::Error;

pub use self::sanitize::{TsvFieldFormat, sanitize_import_field};
use self::sanitize::{sanitize_export_cell, strip_control_chars};
use super::cloze::{MAX_CLOZE_INDEX, MIN_CLOZE_INDEX, cloze_indices};
use super::{
    FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind, NewFsrsCard,
};

/// UTF-8 byte order mark (`U+FEFF`).
pub const UTF8_BOM: &str = "\u{FEFF}";

/// Hard upper bound on Anki `.tsv` import size in bytes (2 MiB).
pub const ANKI_TSV_MAX_BYTES: usize = 2 * 1024 * 1024;
/// Hard upper bound on imported card rows per `.tsv` file.
pub const ANKI_TSV_MAX_ROWS: usize = 2_000;
/// Hard upper bound on tab-separated columns per `.tsv` row.
pub const ANKI_TSV_MAX_COLUMNS: usize = 6;
/// Maximum number of warning lines returned by one import.
pub const ANKI_TSV_MAX_WARNINGS: usize = 50;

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

#[derive(Debug, Clone, Copy)]
struct TsvDirectives {
    html_mode: bool,
    fvoci_escape: bool,
    tags_column: Option<usize>,
    notetype_column: Option<usize>,
}

impl Default for TsvDirectives {
    fn default() -> Self {
        Self {
            html_mode: true,
            fvoci_escape: false,
            tags_column: None,
            notetype_column: None,
        }
    }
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
    let mut cards = Vec::new();
    let mut skipped_count = 0_usize;
    let mut warnings = Vec::new();

    for (index, raw_line) in content.lines().enumerate() {
        let line_no = index + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(directive) = line.strip_prefix('#') {
            apply_directive(&mut directives, directive)?;
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() > ANKI_TSV_MAX_COLUMNS {
            return Err(AnkiTsvError::TooManyColumns {
                line: line_no,
                columns: cols.len(),
                limit: ANKI_TSV_MAX_COLUMNS,
            });
        }
        let parsed = parse_tsv_row(&cols, directives, deck_container_id, line_no, &mut warnings);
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

    Ok(ParsedAnkiTsv {
        cards,
        skipped_count,
        warnings,
    })
}

/// Exports FSRS cards into an Anki-compatible `.tsv` string with optional UTF-8 BOM,
/// sanitizing embedded tabs/newlines and guarding spreadsheet formula prefixes.
#[must_use]
pub fn format_anki_tsv(cards: &[ExportableFsrsCard<'_>], bom: TsvBom) -> String {
    let mut out = String::with_capacity(cards.len() * 128 + 128);
    if bom == TsvBom::WithBom {
        out.push_str(UTF8_BOM);
    }
    out.push_str(
        "#separator:tab\n#html:false\n#fvoci-escape:v1\n#notetype column:1\n#tags column:5\n",
    );
    for card in cards {
        let kind_word = match card.card_kind {
            FsrsCardKind::Qa => "Basic",
            FsrsCardKind::Cloze => "Cloze",
        };
        let front = sanitize_export_cell(card.front);
        let back = sanitize_export_cell(card.back);
        let cloze_col = card.cloze_index.clamp(MIN_CLOZE_INDEX, MAX_CLOZE_INDEX);
        let joined_tags = card.tags.join(" ");
        let tags = sanitize_export_cell(&joined_tags);
        let _ = writeln!(out, "{kind_word}\t{front}\t{back}\t{cloze_col}\t{tags}");
    }
    out
}

fn apply_directive(directives: &mut TsvDirectives, raw: &str) -> Result<(), AnkiTsvError> {
    let Some((key, value)) = raw.split_once(':') else {
        return Ok(());
    };
    let key = key.trim().to_ascii_lowercase();
    let value = value.trim().to_ascii_lowercase();
    match key.as_str() {
        "separator" => {
            if value != "tab" && value != "\\t" {
                return Err(AnkiTsvError::UnsupportedSeparator);
            }
        }
        "html" => {
            directives.html_mode = value != "false";
        }
        "fvoci-escape" => {
            directives.fvoci_escape = value == "v1";
        }
        "tags column" => {
            if let Ok(col) = value.parse::<usize>()
                && (1..=ANKI_TSV_MAX_COLUMNS).contains(&col)
            {
                directives.tags_column = Some(col - 1);
            }
        }
        "notetype column" => {
            if let Ok(col) = value.parse::<usize>()
                && (1..=ANKI_TSV_MAX_COLUMNS).contains(&col)
            {
                directives.notetype_column = Some(col - 1);
            }
        }
        _ => {}
    }
    Ok(())
}

struct RowContext<'a> {
    field_cols: Vec<&'a str>,
    tags_raw: Option<&'a str>,
    format: TsvFieldFormat,
    deck_container_id: Option<&'a str>,
    line_no: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClozeColMode {
    Dedicated,
    Optional,
}

fn parse_tsv_row(
    cols: &[&str],
    directives: TsvDirectives,
    deck_container_id: Option<&str>,
    line_no: usize,
    warnings: &mut Vec<String>,
) -> Vec<NewFsrsCard> {
    let mut explicit_cloze = false;
    let mut explicit_qa = false;
    let mut field_cols = Vec::with_capacity(cols.len());
    let mut tags_raw: Option<&str> = None;

    for (idx, &cell) in cols.iter().enumerate() {
        if directives.notetype_column == Some(idx) {
            let lower = cell.trim().to_ascii_lowercase();
            if lower.contains("cloze") {
                explicit_cloze = true;
            } else if !lower.is_empty() {
                explicit_qa = true;
            }
            continue;
        }
        if directives.tags_column == Some(idx) {
            tags_raw = Some(cell);
            continue;
        }
        field_cols.push(cell);
    }

    let format = if directives.html_mode {
        TsvFieldFormat::Html
    } else if directives.fvoci_escape {
        TsvFieldFormat::FvociEscaped
    } else {
        TsvFieldFormat::PlainText
    };
    let front = sanitize_import_field(field_cols.first().copied().unwrap_or(""), format);
    let back = sanitize_import_field(field_cols.get(1).copied().unwrap_or(""), format);

    if front.is_empty() {
        push_warning(
            warnings,
            format!("line {line_no}: skipped empty front field"),
        );
        return Vec::new();
    }
    if front.chars().count() > FSRS_CARD_TEXT_MAX_CHARS
        || back.chars().count() > FSRS_CARD_TEXT_MAX_CHARS
    {
        push_warning(
            warnings,
            format!("line {line_no}: skipped card exceeding {FSRS_CARD_TEXT_MAX_CHARS} characters"),
        );
        return Vec::new();
    }

    let ctx = RowContext {
        field_cols,
        tags_raw,
        format,
        deck_container_id,
        line_no,
    };
    let indices = cloze_indices(&front);
    if explicit_cloze && indices.is_empty() {
        push_warning(
            warnings,
            format!(
                "line {line_no}: skipped cloze card without a {{{{c1::...}}}} or {{{{...}}}} deletion"
            ),
        );
        return Vec::new();
    }
    if (!explicit_qa || explicit_cloze) && !indices.is_empty() {
        return build_cloze_cards(&ctx, &front, &back, &indices, warnings);
    }
    build_qa_card(&ctx, front, back, warnings)
}

fn build_cloze_cards(
    ctx: &RowContext<'_>,
    front: &str,
    back: &str,
    indices: &[i32],
    warnings: &mut Vec<String>,
) -> Vec<NewFsrsCard> {
    let raw_third = ctx
        .field_cols
        .get(2)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    let mode = if ctx.tags_raw.is_some() || ctx.field_cols.len() >= 4 {
        ClozeColMode::Dedicated
    } else {
        ClozeColMode::Optional
    };
    let explicit_cloze_index = match parse_cloze_index_col(raw_third, mode) {
        Ok(index) => index,
        Err(bad) => {
            push_warning(
                warnings,
                format!(
                    "line {}: skipped cloze card with invalid clozeIndex {bad:?}",
                    ctx.line_no
                ),
            );
            return Vec::new();
        }
    };
    if let Some(index) = explicit_cloze_index
        && !indices.contains(&index)
    {
        push_warning(
            warnings,
            format!(
                "line {}: skipped cloze card with clozeIndex {index} not present in front",
                ctx.line_no
            ),
        );
        return Vec::new();
    }
    let tags_source = ctx.tags_raw.or_else(|| {
        ctx.field_cols
            .get(if explicit_cloze_index.is_some() { 3 } else { 2 })
            .copied()
    });
    let tags = parse_row_tags(tags_source, ctx.format);
    let chosen: Vec<i32> = explicit_cloze_index.map_or_else(|| indices.to_vec(), |i| vec![i]);
    chosen
        .into_iter()
        .map(|cloze_index| NewFsrsCard {
            deck_container_id: ctx.deck_container_id.map(str::to_owned),
            card_kind: FsrsCardKind::Cloze,
            front: front.to_owned(),
            back: back.to_owned(),
            cloze_index,
            tags: tags.clone(),
            source: None,
        })
        .collect()
}

fn build_qa_card(
    ctx: &RowContext<'_>,
    front: String,
    back: String,
    warnings: &mut Vec<String>,
) -> Vec<NewFsrsCard> {
    if back.is_empty() {
        push_warning(
            warnings,
            format!(
                "line {}: skipped Q/A card with empty back field",
                ctx.line_no
            ),
        );
        return Vec::new();
    }
    let raw_third = ctx
        .field_cols
        .get(2)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    let tags_source = ctx.tags_raw.or_else(|| {
        let idx = if ctx.field_cols.len() >= 4
            && raw_third.and_then(|v| v.parse::<i32>().ok()).is_some()
        {
            3
        } else {
            2
        };
        ctx.field_cols.get(idx).copied()
    });
    let tags = parse_row_tags(tags_source, ctx.format);
    vec![NewFsrsCard {
        deck_container_id: ctx.deck_container_id.map(str::to_owned),
        card_kind: FsrsCardKind::Qa,
        front,
        back,
        cloze_index: MIN_CLOZE_INDEX,
        tags,
        source: None,
    }]
}

fn parse_cloze_index_col(raw: Option<&str>, mode: ClozeColMode) -> Result<Option<i32>, &str> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if let Ok(parsed) = value.parse::<i32>() {
        return Ok(Some(parsed));
    }
    match mode {
        ClozeColMode::Dedicated => Err(value),
        ClozeColMode::Optional => Ok(None),
    }
}

fn parse_row_tags(tags_source: Option<&str>, format: TsvFieldFormat) -> Vec<String> {
    let Some(raw) = tags_source else {
        return Vec::new();
    };
    if format == TsvFieldFormat::FvociEscaped {
        let decoded = sanitize_import_field(raw, TsvFieldFormat::FvociEscaped);
        parse_tags(&decoded)
    } else {
        parse_tags(raw)
    }
}

fn push_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < ANKI_TSV_MAX_WARNINGS {
        warnings.push(message);
    }
}

fn parse_tags(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for token in raw.split_whitespace() {
        let cleaned = strip_control_chars(token);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() || trimmed.chars().count() > FSRS_TAG_MAX_CHARS {
            continue;
        }
        if !tags.iter().any(|existing: &String| existing == trimmed) {
            tags.push(trimmed.to_owned());
            if tags.len() >= FSRS_MAX_TAGS {
                break;
            }
        }
    }
    tags
}

#[cfg(test)]
mod tests;
