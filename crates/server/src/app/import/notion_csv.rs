//! Notion CSV database parser and column type inference.
//!
//! Infers fvoci card property definitions (`select`, `multiSelect`, `date`, `checkbox`,
//! `number`, `url`, `text`) from Notion CSV export column values and produces validated
//! property values conforming to `fvoci_model::card_property` and `fvoci_model::date_value`.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    CardPropertyDefinition, JsonMap, PROPERTY_NAME_MAX_CHARS, PropertyColor, PropertyOption,
    PropertyType, check_date_value, is_email_address, is_web_address, new_id,
    parse_checkbox as parse_spreadsheet_checkbox, parse_day as parse_spreadsheet_day,
    parse_number as parse_spreadsheet_number,
};
use serde_json::{Map, Value};

use super::markdown::is_allowed_href;
use super::staged_authors::{StagedAuthor, find_csv_author_column, parse_csv_author_cell};
use super::summary::{BundleLimits, cap_property_name, truncate_chars};
use crate::error::{AppError, Reason};

/// Rotating option colors assigned to inferred `select` / `multiSelect` columns.
const OPTION_COLORS: [PropertyColor; 9] = {
    use PropertyColor::{Blue, Brown, Gray, Green, Orange, Pink, Purple, Red, Yellow};
    [Blue, Green, Orange, Purple, Yellow, Pink, Gray, Brown, Red]
};

/// Inferred property kind for one non-title column of a Notion CSV database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InferredKind {
    Checkbox,
    Number,
    Date,
    Url,
    Email,
    MultiSelect,
    Select,
    Text,
}

impl InferredKind {
    pub(crate) const fn property_type(self) -> PropertyType {
        match self {
            Self::Checkbox => PropertyType::Checkbox,
            Self::Number => PropertyType::Number,
            Self::Date => PropertyType::Date,
            Self::Url => PropertyType::Url,
            Self::Email => PropertyType::Email,
            Self::MultiSelect => PropertyType::MultiSelect,
            Self::Select => PropertyType::Select,
            Self::Text => PropertyType::Text,
        }
    }
}

/// One parsed data row of a Notion CSV database.
#[derive(Debug)]
pub(crate) struct ParsedCsvRow {
    pub(crate) title: String,
    pub(crate) properties: JsonMap,
    pub(crate) authors: Vec<StagedAuthor>,
}

/// Complete parsed CSV database ready to turn into a fvoci Board.
#[derive(Debug)]
pub(crate) struct ParsedCsvDatabase {
    pub(crate) card_properties: Vec<CardPropertyDefinition>,
    pub(crate) all_property_ids: Vec<String>,
    pub(crate) first_select: Option<(String, Vec<String>)>,
    pub(crate) rows: Vec<ParsedCsvRow>,
    pub(crate) truncated_headers: Vec<String>,
}

/// Parses a Notion CSV database string and infers fvoci card property definitions,
/// enforcing both per-CSV limits (`limits.max_csv_rows`, `limits.max_csv_columns`) and
/// the caller's remaining bundle-wide row budget (`max_rows`).
///
/// # Errors
///
/// Returns 400 if the CSV is malformed or contains U+0000, or 413 if row or column count
/// exceeds `max_rows` / `limits.max_csv_rows` / `limits.max_csv_columns`.
pub(crate) fn parse_notion_csv_bounded(
    raw: &str,
    limits: &BundleLimits,
    max_rows: usize,
) -> Result<ParsedCsvDatabase, AppError> {
    if raw.contains('\0') {
        return Err(AppError::bad_request("CSV input contains U+0000 character"));
    }
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(true)
        .from_reader(clean.as_bytes());

    let headers: Vec<String> = reader
        .headers()
        .map_err(|error| AppError::bad_request(format_args!("invalid CSV header: {error}")))?
        .iter()
        .map(|header| header.trim().to_owned())
        .collect();
    if headers.is_empty() {
        return Ok(ParsedCsvDatabase {
            card_properties: Vec::new(),
            all_property_ids: Vec::new(),
            first_select: None,
            rows: Vec::new(),
            truncated_headers: Vec::new(),
        });
    }
    if headers.len() > limits.max_csv_columns {
        let limit = u64::try_from(limits.max_csv_columns).unwrap_or(u64::MAX);
        return Err(AppError::too_large(
            format_args!(
                "CSV database has more than {} columns",
                limits.max_csv_columns
            ),
            limit,
        )
        .with_reason(Reason::ArchiveTooLarge));
    }

    let row_cap = limits.max_csv_rows.min(max_rows);
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    for record in reader.records() {
        let record = record
            .map_err(|error| AppError::bad_request(format_args!("invalid CSV record: {error}")))?;
        if record.len() > limits.max_csv_columns {
            let limit = u64::try_from(limits.max_csv_columns).unwrap_or(u64::MAX);
            return Err(AppError::too_large(
                format_args!("CSV row has more than {} columns", limits.max_csv_columns),
                limit,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        if record.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        if raw_rows.len() >= row_cap {
            let limit = u64::try_from(row_cap).unwrap_or(u64::MAX);
            return Err(AppError::too_large(
                format_args!("CSV database exceeds row limit of {row_cap}"),
                limit,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        let cells: Vec<String> = record.iter().map(|cell| cell.trim().to_owned()).collect();
        raw_rows.push(cells);
    }

    Ok(build_database(&headers, &raw_rows))
}

#[cfg(test)]
pub(crate) fn parse_notion_csv(
    raw: &str,
    limits: &BundleLimits,
) -> Result<ParsedCsvDatabase, AppError> {
    parse_notion_csv_bounded(raw, limits, limits.max_csv_rows)
}

struct ColumnPlan {
    prop_id: String,
    kind: InferredKind,
    options: HashMap<String, String>,
    option_ids: Vec<String>,
    definition: CardPropertyDefinition,
}

fn build_database(headers: &[String], raw_rows: &[Vec<String>]) -> ParsedCsvDatabase {
    let mut plans = Vec::with_capacity(headers.len().saturating_sub(1));
    let mut seen_names = HashSet::with_capacity(headers.len());
    let mut truncated_headers = Vec::new();
    for (col_index, header) in headers.iter().enumerate().skip(1) {
        let values: Vec<&str> = raw_rows
            .iter()
            .filter_map(|row| row.get(col_index).map(String::as_str))
            .filter(|value| !value.is_empty())
            .collect();
        let raw_name = if header.is_empty() {
            format!("Column {col_index}")
        } else {
            header.clone()
        };
        let (col_name, truncated) = cap_property_name(&raw_name, &mut seen_names);
        if truncated {
            truncated_headers.push(truncate_chars(raw_name.trim(), 80));
        }
        let kind = infer_column_kind(&col_name, &values);
        plans.push(build_column_plan(&col_name, kind, &values));
    }

    // The first column is the card's title, never its author.
    let author_col = headers
        .get(1..)
        .and_then(find_csv_author_column)
        .map(|idx| idx + 1);
    let mut rows = Vec::with_capacity(raw_rows.len());
    for raw_row in raw_rows {
        let title = raw_row
            .first()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .unwrap_or("Untitled")
            .to_owned();
        let mut properties = JsonMap::new();
        for (plan_idx, plan) in plans.iter().enumerate() {
            let cell = raw_row.get(plan_idx + 1).map_or("", String::as_str).trim();
            if cell.is_empty() {
                continue;
            }
            if let Some(value) = convert_cell(cell, plan) {
                properties.insert(plan.prop_id.clone(), value);
            }
        }
        let authors = author_col
            .and_then(|idx| raw_row.get(idx))
            .map_or_else(Vec::new, |cell| parse_csv_author_cell(cell));
        rows.push(ParsedCsvRow {
            title,
            properties,
            authors,
        });
    }

    let first_select = plans
        .iter()
        .find(|plan| plan.kind == InferredKind::Select)
        .map(|plan| (plan.prop_id.clone(), plan.option_ids.clone()));
    let all_property_ids = plans.iter().map(|plan| plan.prop_id.clone()).collect();
    let card_properties = plans.into_iter().map(|plan| plan.definition).collect();
    ParsedCsvDatabase {
        card_properties,
        all_property_ids,
        first_select,
        rows,
        truncated_headers,
    }
}

fn build_column_plan(name: &str, kind: InferredKind, values: &[&str]) -> ColumnPlan {
    let prop_id = new_id();
    let mut options_map = HashMap::new();
    let mut option_ids = Vec::new();
    let mut options_list = Vec::new();

    if matches!(kind, InferredKind::Select | InferredKind::MultiSelect) {
        let tokens: Vec<&str> = match kind {
            InferredKind::Select => values.to_vec(),
            InferredKind::MultiSelect => values
                .iter()
                .flat_map(|cell| cell.split(',').map(str::trim))
                .filter(|token| !token.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        for token in tokens {
            if !options_map.contains_key(token) {
                let opt_id = new_id();
                let color = OPTION_COLORS[options_list.len() % OPTION_COLORS.len()];
                options_map.insert(token.to_owned(), opt_id.clone());
                option_ids.push(opt_id.clone());
                options_list.push(PropertyOption::new(opt_id, token, color));
            }
        }
    }

    let definition = CardPropertyDefinition {
        options: options_list,
        ..CardPropertyDefinition::new(
            prop_id.clone(),
            truncate_chars(name.trim(), PROPERTY_NAME_MAX_CHARS),
            kind.property_type(),
        )
    };
    ColumnPlan {
        prop_id,
        kind,
        options: options_map,
        option_ids,
        definition,
    }
}

/// Infers the most specific fvoci property type matching all non-empty `values` in a column.
pub(crate) fn infer_column_kind(header: &str, values: &[&str]) -> InferredKind {
    if values.is_empty() {
        return InferredKind::Text;
    }
    if values.iter().all(|value| parse_checkbox(value).is_some()) {
        return InferredKind::Checkbox;
    }
    if values.iter().all(|value| parse_number(value).is_some()) {
        return InferredKind::Number;
    }
    if values
        .iter()
        .all(|value| parse_notion_date(value).is_some())
    {
        return InferredKind::Date;
    }
    if values.iter().all(|value| is_http_url(value)) {
        return InferredKind::Url;
    }
    if values.iter().all(|value| is_email_address(value)) {
        return InferredKind::Email;
    }
    if looks_like_multi_select(values) {
        return InferredKind::MultiSelect;
    }
    if looks_like_select(header, values) {
        return InferredKind::Select;
    }
    InferredKind::Text
}

fn convert_cell(cell: &str, plan: &ColumnPlan) -> Option<Value> {
    match plan.kind {
        InferredKind::Checkbox => parse_checkbox(cell)
            .filter(|&checked| checked)
            .map(|_| Value::String("true".to_owned())),
        InferredKind::Number => parse_number(cell).map(Value::String),
        InferredKind::Date => parse_notion_date(cell).map(Value::Object),
        InferredKind::Url | InferredKind::Email | InferredKind::Text => {
            Some(Value::String(cell.to_owned()))
        }
        InferredKind::Select => plan.options.get(cell).cloned().map(Value::String),
        InferredKind::MultiSelect => {
            let mut seen = HashSet::new();
            let ids: Vec<Value> = cell
                .split(',')
                .map(str::trim)
                .filter_map(|token| plan.options.get(token))
                .filter(|opt_id| seen.insert(opt_id.as_str()))
                .map(|opt_id| Value::String(opt_id.clone()))
                .collect();
            (!ids.is_empty()).then_some(Value::Array(ids))
        }
    }
}

fn parse_checkbox(raw: &str) -> Option<bool> {
    let trimmed = raw.trim();
    match trimmed {
        "☑" => return Some(true),
        "☐" | "✗" => return Some(false),
        // Avoid misclassifying binary numeric (`0`/`1`) or single-letter select columns.
        "0" | "1" | "o" | "O" | "x" | "X" | "y" | "Y" | "n" | "N" => return None,
        _ => {}
    }
    parse_spreadsheet_checkbox(trimmed)
}

fn parse_number(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(['$', '€', '£', '₩', '¥'])
        .unwrap_or(trimmed);
    let stripped = stripped.strip_suffix('%').unwrap_or(stripped).trim();
    parse_spreadsheet_number(stripped)
}

fn is_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    is_web_address(trimmed) && is_allowed_href(trimmed)
}

fn looks_like_multi_select(values: &[&str]) -> bool {
    if values.iter().any(|value| value.contains('\n')) {
        return false;
    }
    let mut has_multi = false;
    let mut distinct = HashSet::new();
    for value in values {
        let tokens: Vec<&str> = value
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() || tokens.len() > 10 {
            return false;
        }
        if tokens.len() >= 2 {
            has_multi = true;
        }
        for token in tokens {
            if token.chars().count() > 40
                || token.split_whitespace().count() > 4
                || token.ends_with('.')
            {
                return false;
            }
            distinct.insert(token);
        }
    }
    has_multi && distinct.len() <= 30
}

fn looks_like_select(header: &str, values: &[&str]) -> bool {
    if values
        .iter()
        .any(|value| value.contains([',', '\n']) || value.chars().count() > 40)
    {
        return false;
    }
    if values
        .iter()
        .any(|value| value.split_whitespace().count() > 4 || value.ends_with('.'))
    {
        return false;
    }
    let distinct: HashSet<&str> = values.iter().copied().collect();
    if distinct.is_empty() || distinct.len() > 20 {
        return false;
    }
    let repeats = distinct.len() < values.len();
    let lower = header.trim().to_ascii_lowercase();
    let select_header = matches!(
        lower.as_str(),
        "status"
            | "stage"
            | "priority"
            | "category"
            | "type"
            | "state"
            | "phase"
            | "상태"
            | "우선순위"
            | "분류"
    );
    repeats || select_header || (values.len() >= 2 && distinct.len() <= 10)
}

/// Parses a Notion CSV date cell (single day or range) into a validated fvoci date object.
pub(crate) fn parse_notion_date(raw: &str) -> Option<JsonMap> {
    let trimmed = raw.trim();
    let range = trimmed.split_once('→').or_else(|| trimmed.split_once("->"));
    let mut map = Map::new();
    if let Some((start, end)) = range {
        let from = parse_single_day(start)?;
        let to = parse_single_day(end)?;
        map.insert("from".to_owned(), Value::String(from.clone()));
        if to > from {
            map.insert("to".to_owned(), Value::String(to));
        }
    } else {
        let from = parse_single_day(trimmed)?;
        map.insert("from".to_owned(), Value::String(from));
    }
    check_date_value(&map).ok()?;
    Some(map)
}

fn parse_single_day(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip optional trailing timezone label like "(UTC)" or "(KST)".
    let without_tz = trimmed.split('(').next().unwrap_or(trimmed).trim();
    if let Some(day) = parse_spreadsheet_day(without_tz) {
        return Some(day);
    }
    if let Ok(ts) = trimmed.parse::<jiff::Timestamp>() {
        return Some(jiff::tz::TimeZone::UTC.to_datetime(ts).date().to_string());
    }
    parse_english_month_day(without_tz)
}

fn parse_english_month_day(text: &str) -> Option<String> {
    let mut parts = text.split_whitespace();
    let month_str = parts.next()?;
    let day_str = parts.next()?.trim_end_matches(',');
    let year_str = parts.next()?.trim_end_matches(',');
    let month = month_number(month_str)?;
    let day: u32 = day_str.parse().ok()?;
    let year: u32 = year_str.parse().ok()?;
    let formatted = format!("{year:04}-{month:02}-{day:02}");
    is_valid_day(&formatted).then_some(formatted)
}

fn month_number(word: &str) -> Option<u32> {
    const MONTHS: &str =
        "january february march april may june july august september october november december";
    let lower = word.to_ascii_lowercase();
    MONTHS
        .split_whitespace()
        .position(|full| {
            lower == full || lower == full[..3] || (full == "september" && lower == "sept")
        })
        .map(|i| u32::try_from(i + 1).unwrap_or(12))
}

fn is_valid_day(day: &str) -> bool {
    let mut map = Map::new();
    map.insert("from".to_owned(), Value::String(day.to_owned()));
    check_date_value(&map).is_ok()
}
