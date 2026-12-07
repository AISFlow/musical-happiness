//! Row-level Anki `.tsv` directive handling, cloze/Q&A card construction, and tag parsing.

use super::super::cloze::{MIN_CLOZE_INDEX, cloze_indices};
use super::super::{
    FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind, NewFsrsCard,
};
use super::quote::unguard_formula_cell;
use super::sanitize::{TsvFieldFormat, sanitize_import_field, strip_control_chars};
use super::{ANKI_TSV_MAX_COLUMNS, ANKI_TSV_MAX_WARNINGS, AnkiTsvError};

#[derive(Debug, Clone, Copy)]
pub(super) struct TsvDirectives {
    pub(super) html_mode: bool,
    pub(super) fvoci_format: bool,
    pub(super) tags_column: Option<usize>,
    pub(super) notetype_column: Option<usize>,
}

impl Default for TsvDirectives {
    fn default() -> Self {
        Self {
            html_mode: true,
            fvoci_format: false,
            tags_column: None,
            notetype_column: None,
        }
    }
}

pub(super) fn apply_directive(
    directives: &mut TsvDirectives,
    raw: &str,
) -> Result<(), AnkiTsvError> {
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
        "fvoci-format" => {
            directives.fvoci_format = value == "v1";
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
    fvoci_format: bool,
    deck_container_id: Option<&'a str>,
    line_no: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClozeColMode {
    Dedicated,
    Optional,
}

pub(super) fn parse_tsv_row(
    cols: &[String],
    directives: TsvDirectives,
    deck_container_id: Option<&str>,
    line_no: usize,
    warnings: &mut Vec<String>,
) -> Vec<NewFsrsCard> {
    let mut explicit_cloze = false;
    let mut explicit_qa = false;
    let mut field_cols = Vec::with_capacity(cols.len());
    let mut tags_raw: Option<&str> = None;

    for (idx, cell) in cols.iter().enumerate() {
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
            tags_raw = Some(cell.as_str());
            continue;
        }
        field_cols.push(cell.as_str());
    }

    let format = if directives.html_mode {
        TsvFieldFormat::Html
    } else if directives.fvoci_format {
        TsvFieldFormat::FvociPlain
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
        fvoci_format: directives.fvoci_format,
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
    let mode = if ctx.fvoci_format {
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

fn is_ascii_integer(value: &str) -> bool {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn parse_cloze_index_col(raw: Option<&str>, mode: ClozeColMode) -> Result<Option<i32>, &str> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if is_ascii_integer(value) {
        return value.parse::<i32>().map(Some).map_err(|_| value);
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
    let unguarded = if format == TsvFieldFormat::FvociPlain {
        unguard_formula_cell(raw)
    } else {
        raw
    };
    parse_tags(unguarded)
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
