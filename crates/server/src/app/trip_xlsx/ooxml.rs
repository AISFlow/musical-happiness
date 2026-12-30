//! Bounded pure-Rust OOXML (`.xlsx`) reader using workspace `zip` crate.
//!
//! Enforces strict ZIP-bomb ceilings (`<= 128` entries, `<= 64` sheets, `<= 32 MiB` for what
//! the archive decompresses to and what its cells hold together, `<= 20,000` rows/sheet,
//! `<= 64` columns/row, `<= 32,767` characters a cell) and decodes `sharedStrings.xml`,
//! `inlineStr`, Excel serial dates/times, `<hyperlinks>`, and `=HYPERLINK("url", "label")`.
//!
//! A cell that shows a shared string holds the table's own text (`Arc<str>`), and every
//! shared-string entry and every cell is charged what it holds against the same budget as
//! the archive: a short sheet that names one long shared string many times, or a table of
//! millions of empty entries, is refused, not copied. Only the sheets the importer reads
//! are parsed; links other than `http`/`https` are dropped, and so are NUL and the other
//! control characters but tab and line ends.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::sync::Arc;

use fvoci_model::{add_days, format_hhmm, is_calendar_date};
use zip::ZipArchive;

use crate::error::AppError;
use crate::file_text::zip_guard::open_zip_slice;

mod links;
mod sheet;
use sheet::parse_worksheet_rows;

/// Maximum total decompressed bytes read across all XML parts of one `.xlsx` archive, and
/// held by its parsed cells (32 MiB).
const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
/// Maximum worksheets a workbook may list.
const MAX_SHEETS: usize = 64;
/// Maximum characters of one cell, as in Excel.
const MAX_CELL_CHARS: usize = 32_767;
/// Maximum ZIP entries accepted in a single `.xlsx` archive.
const MAX_ZIP_ENTRIES: usize = 128;
/// Maximum rows parsed per worksheet (accommodates 5,000 expenses + 200 travelers + notes).
const MAX_SHEET_ROWS: usize = 20_000;
/// Maximum columns parsed per row.
const MAX_ROW_COLS: usize = 64;
/// What one shared-string entry is charged beyond its text: its slot in the table and the
/// allocation behind it (bytes). An empty entry is charged it too, so a table of millions
/// of `<si/>` is refused rather than held.
const SHARED_STRING_OVERHEAD: usize = 48;

/// A single parsed worksheet cell holding display text and an optional `http`/`https` link.
#[derive(Debug, Clone, Default)]
pub(super) struct XlsxCell {
    pub(super) text: Arc<str>,
    pub(super) hyperlink: Option<Arc<str>>,
    pub(super) is_numeric: bool,
}

/// One parsed worksheet: display name and rows of indexed cells.
#[derive(Debug, Clone)]
pub(super) struct ParsedSheet {
    pub(super) name: String,
    pub(super) rows: Vec<Vec<XlsxCell>>,
}

/// The sheets of a workbook the importer reads, parsed, and the names of those it does
/// not, which are not parsed.
#[derive(Debug, Default)]
pub(super) struct Workbook {
    pub(super) sheets: Vec<ParsedSheet>,
    pub(super) skipped: Vec<String>,
}

/// The refusal of a workbook whose cells would hold more than the budget.
fn over_budget() -> AppError {
    AppError::unprocessable_entity("xlsx cells exceed the safe size limit")
}

/// Takes `bytes` from `budget`, or refuses the workbook.
fn charge(budget: &mut usize, bytes: usize) -> Result<(), AppError> {
    *budget = budget.checked_sub(bytes).ok_or_else(over_budget)?;
    Ok(())
}

/// Refuses a cell longer than Excel's limit.
fn check_cell_chars(text: &str) -> Result<(), AppError> {
    if text.chars().count() > MAX_CELL_CHARS {
        return Err(AppError::unprocessable_entity(
            "an xlsx cell holds more than 32,767 characters",
        ));
    }
    Ok(())
}

/// Parses `.xlsx` ZIP bytes into the worksheets `wanted` names, returning `422` on
/// malformed/oversized inputs.
pub(super) fn read_workbook_sheets(
    bytes: &[u8],
    wanted: impl Fn(&str) -> bool,
) -> Result<Workbook, AppError> {
    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        return Err(AppError::unprocessable_entity(
            "uploaded file is not a valid .xlsx archive",
        ));
    }
    let mut archive = open_zip_slice(bytes, MAX_ZIP_ENTRIES).map_err(|err| {
        AppError::unprocessable_entity(if err.is_too_many_entries() {
            "xlsx archive entry count is empty or exceeds safety bounds"
        } else {
            "cannot open .xlsx zip archive"
        })
    })?;
    if archive.is_empty() {
        return Err(AppError::unprocessable_entity(
            "xlsx archive entry count is empty or exceeds safety bounds",
        ));
    }
    let mut budget = MAX_DECOMPRESSED_BYTES;
    let workbook_xml = read_zip_text(&mut archive, "xl/workbook.xml", &mut budget)?
        .ok_or_else(|| AppError::unprocessable_entity("xlsx archive is missing xl/workbook.xml"))?;
    let rels_xml =
        read_zip_text(&mut archive, "xl/_rels/workbook.xml.rels", &mut budget)?.unwrap_or_default();
    let shared_xml =
        read_zip_text(&mut archive, "xl/sharedStrings.xml", &mut budget)?.unwrap_or_default();

    let shared_strings = parse_shared_strings(&shared_xml, &mut budget)?;
    drop(shared_xml);
    let rel_targets = parse_relationships(&rels_xml);
    let sheet_refs = parse_workbook_sheets(&workbook_xml);
    if sheet_refs.is_empty() {
        return Err(AppError::unprocessable_entity(
            "xlsx workbook contains no worksheets",
        ));
    }
    if sheet_refs.len() > MAX_SHEETS {
        return Err(AppError::unprocessable_entity(
            "xlsx workbook lists more than 64 worksheets",
        ));
    }

    let mut book = Workbook::default();
    for (idx, (name, rid)) in sheet_refs.into_iter().enumerate() {
        if !wanted(&name) {
            book.skipped.push(name);
            continue;
        }
        let target = rel_targets.get(&rid).map_or_else(
            || format!("xl/worksheets/sheet{}.xml", idx + 1),
            |t| resolve_xl_path(t),
        );
        let Some(sheet_xml) = read_zip_text(&mut archive, &target, &mut budget)? else {
            continue;
        };
        let rels_path = sheet_rels_for(&target);
        let hyperlinks = read_zip_text(&mut archive, &rels_path, &mut budget)?
            .map_or_default(|xml| parse_relationships(&xml));
        let shared = Shared {
            strings: &shared_strings,
            rels: &hyperlinks,
        };
        let rows = parse_worksheet_rows(&sheet_xml, &shared, &mut budget)?;
        book.sheets.push(ParsedSheet { name, rows });
    }
    if book.sheets.is_empty() && book.skipped.is_empty() {
        return Err(AppError::unprocessable_entity(
            "xlsx workbook contains no readable worksheets",
        ));
    }
    Ok(book)
}

/// What every cell of a sheet may name: the shared strings and the sheet's relationships.
struct Shared<'a> {
    strings: &'a [Arc<str>],
    rels: &'a HashMap<String, String>,
}

/// Converts either `YYYY-MM-DD` text or an Excel 1900 serial date integer into `YYYY-MM-DD`.
pub(super) fn parse_cell_date(cell: &XlsxCell) -> Option<String> {
    let s = cell.text.trim();
    if s.is_empty() {
        return None;
    }
    let normalized = s.replace(['.', '/'], "-");
    if is_calendar_date(&normalized) {
        return Some(normalized);
    }
    if let Some(prefix) = normalized.get(..10)
        && is_calendar_date(prefix)
    {
        return Some(prefix.to_owned());
    }
    if cell.is_numeric
        && let Ok(serial) = s.parse::<f64>()
        && (1.0..=100_000.0).contains(&serial)
        && let Ok(days) = format!("{:.0}", serial.floor()).parse::<i64>()
    {
        return add_days("1899-12-30", days);
    }
    None
}

/// Converts `HH:MM`, `H:MM`, or Excel fractional-day float (`0.375` -> `"09:00"`) into `HH:MM`.
pub(super) fn parse_cell_time(cell: &XlsxCell) -> Option<String> {
    let s = cell.text.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((h, m)) = s.split_once(':')
        && let (Ok(hh), Ok(mm)) = (
            h.trim().parse::<u32>(),
            m.trim().get(..2).unwrap_or(m.trim()).parse::<u32>(),
        )
        && hh < 24
        && mm < 60
    {
        return Some(format!("{hh:02}:{mm:02}"));
    }
    if cell.is_numeric
        && let Ok(val) = s.parse::<f64>()
        && val.is_finite()
        && val >= 0.0
    {
        let total = (val.fract() * 1440.0).round();
        if (0.0..1440.0).contains(&total)
            && let Ok(mins) = format!("{total:.0}").parse::<i32>()
        {
            return format_hhmm(mins);
        }
    }
    None
}

fn read_zip_text(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
    budget: &mut usize,
) -> Result<Option<String>, AppError> {
    let normalized = path.trim_start_matches('/');
    let mut entry = match archive.by_name(normalized) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(AppError::unprocessable_entity("invalid xlsx zip entry")),
    };
    let max_read = (*budget).saturating_add(1);
    let mut buf = Vec::new();
    entry
        .by_ref()
        .take(u64::try_from(max_read).unwrap_or(u64::MAX))
        .read_to_end(&mut buf)
        .map_err(|_| AppError::unprocessable_entity("corrupt or unreadable xlsx entry"))?;
    if buf.len() > *budget {
        return Err(AppError::unprocessable_entity(
            "xlsx archive exceeds safe decompression limit",
        ));
    }
    *budget = budget.saturating_sub(buf.len());
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| AppError::unprocessable_entity("xlsx xml entry is not valid UTF-8"))
}

fn resolve_xl_path(target: &str) -> String {
    let trimmed = target.trim_start_matches('/');
    if trimmed.starts_with("xl/") {
        trimmed.to_owned()
    } else {
        format!("xl/{trimmed}")
    }
}

fn sheet_rels_for(sheet_path: &str) -> String {
    match sheet_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{sheet_path}.rels"),
    }
}

/// The entries of `sharedStrings.xml`, each charged against `budget` before it is held
/// ([`SHARED_STRING_OVERHEAD`] and its text); the empty ones share one allocation.
fn parse_shared_strings(xml: &str, budget: &mut usize) -> Result<Vec<Arc<str>>, AppError> {
    let empty: Arc<str> = Arc::from("");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = find_tag_start(rest, "si") {
        rest = &rest[start..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        if rest[..tag_end].ends_with('/') {
            charge(budget, SHARED_STRING_OVERHEAD)?;
            out.push(Arc::clone(&empty));
            rest = &rest[tag_end + 1..];
            continue;
        }
        let body_start = tag_end + 1;
        let Some(close) = rest[body_start..].find("</si>") else {
            break;
        };
        let text = collect_text_elements(&rest[body_start..body_start + close]);
        check_cell_chars(&text)?;
        let trimmed = text.trim();
        charge(budget, SHARED_STRING_OVERHEAD + trimmed.len())?;
        out.push(if trimmed.is_empty() {
            Arc::clone(&empty)
        } else {
            Arc::from(trimmed)
        });
        rest = &rest[body_start + close + 5..];
    }
    Ok(out)
}

fn parse_relationships(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut rest = xml;
    while let Some(pos) = find_tag_start(rest, "Relationship") {
        rest = &rest[pos..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=end];
        if let (Some(id), Some(target)) = (xml_attr(tag, "Id"), xml_attr(tag, "Target")) {
            map.insert(id, target);
        }
        rest = &rest[end + 1..];
    }
    map
}

fn parse_workbook_sheets(xml: &str) -> Vec<(String, String)> {
    let mut sheets = Vec::new();
    let mut rest = xml;
    while let Some(pos) = find_tag_start(rest, "sheet") {
        rest = &rest[pos..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=end];
        if let Some(name) = xml_attr(tag, "name") {
            let rid = xml_attr(tag, "r:id")
                .or_else(|| xml_attr(tag, "id"))
                .unwrap_or_default();
            sheets.push((name, rid));
        }
        rest = &rest[end + 1..];
    }
    sheets
}

fn find_tag_start(xml: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut offset = 0;
    while let Some(pos) = xml[offset..].find(&needle) {
        let abs = offset + pos;
        let after = abs + needle.len();
        if let Some(next) = xml[after..].bytes().next()
            && matches!(next, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n')
        {
            return Some(abs);
        }
        offset = after;
    }
    None
}

fn xml_attr(tag: &str, attr: &str) -> Option<String> {
    for (delim, quote) in [(format!("{attr}=\""), '"'), (format!("{attr}='"), '\'')] {
        let mut offset = 0;
        while let Some(pos) = tag[offset..].find(&delim) {
            let abs = offset + pos;
            if abs > 0 && tag.as_bytes()[abs - 1].is_ascii_whitespace() {
                let start = abs + delim.len();
                let end = tag[start..].find(quote)?;
                return Some(unescape_xml(&tag[start..start + end]));
            }
            offset = abs + delim.len();
        }
    }
    None
}

fn extract_element_text(inner: &str, tag: &str) -> Option<String> {
    let start = find_tag_start(inner, tag)?;
    let rest = &inner[start..];
    let tag_end = rest.find('>')?;
    if rest[..tag_end].ends_with('/') {
        return Some(String::new());
    }
    let body_start = tag_end + 1;
    let close_tag = format!("</{tag}>");
    let close = rest[body_start..].find(&close_tag)?;
    Some(unescape_xml(&rest[body_start..body_start + close]))
}

fn collect_text_elements(inner: &str) -> String {
    let mut out = String::new();
    let mut rest = inner;
    while let Some(start) = find_tag_start(rest, "t") {
        rest = &rest[start..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        if rest[..tag_end].ends_with('/') {
            rest = &rest[tag_end + 1..];
            continue;
        }
        let body_start = tag_end + 1;
        let Some(close) = rest[body_start..].find("</t>") else {
            break;
        };
        out.push_str(&unescape_xml(&rest[body_start..body_start + close]));
        rest = &rest[body_start + close + 4..];
    }
    out
}

/// Whether `ch` stays in a cell's text: anything but NUL and the other control
/// characters, tab and line ends kept.
fn kept_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r') || !ch.is_control()
}

/// Decodes the entities of `raw` and drops the characters [`kept_char`] does not keep,
/// whether written as they are or as `&#0;`.
fn unescape_xml(raw: &str) -> String {
    let mut decoded = decode_entities(raw);
    decoded.retain(kept_char);
    decoded
}

fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            out.push_str(rest);
            return out;
        };
        let entity = &rest[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Ok(code) = u32::from_str_radix(&entity[2..], 16)
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Ok(code) = entity[1..].parse::<u32>()
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}
