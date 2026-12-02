//! Bounded pure-Rust OOXML (`.xlsx`) reader using workspace `zip` crate.
//!
//! Enforces strict ZIP-bomb ceilings (`<= 128` entries, `<= 32 MiB` cumulative decompressed
//! bytes, `<= 5,000` rows/sheet, `<= 64` columns/row) and decodes `sharedStrings.xml`,
//! `inlineStr`, Excel serial dates/times, `<hyperlinks>`, and `=HYPERLINK("url", "label")`.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};

use fvoci_model::{add_days, format_hhmm, is_calendar_date};
use zip::ZipArchive;

use crate::error::AppError;

/// Maximum total decompressed bytes read across all XML parts of one `.xlsx` archive (32 MiB).
const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
/// Maximum ZIP entries accepted in a single `.xlsx` archive.
const MAX_ZIP_ENTRIES: usize = 128;
/// Maximum rows parsed per worksheet.
const MAX_SHEET_ROWS: usize = 5_000;
/// Maximum columns parsed per row.
const MAX_ROW_COLS: usize = 64;

/// A single parsed worksheet cell holding display text and an optional hyperlink URL.
#[derive(Debug, Clone, Default)]
pub(super) struct XlsxCell {
    pub(super) text: String,
    pub(super) hyperlink: Option<String>,
    pub(super) is_numeric: bool,
}

/// One parsed worksheet: display name and rows of indexed cells.
#[derive(Debug, Clone)]
pub(super) struct ParsedSheet {
    pub(super) name: String,
    pub(super) rows: Vec<Vec<XlsxCell>>,
}

/// Parses `.xlsx` ZIP bytes into worksheets, returning `422` on malformed/oversized inputs.
pub(super) fn read_workbook_sheets(bytes: &[u8]) -> Result<Vec<ParsedSheet>, AppError> {
    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        return Err(AppError::unprocessable_entity(
            "uploaded file is not a valid .xlsx archive",
        ));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| AppError::unprocessable_entity("cannot open .xlsx zip archive"))?;
    if archive.is_empty() || archive.len() > MAX_ZIP_ENTRIES {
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

    let shared_strings = parse_shared_strings(&shared_xml);
    let rel_targets = parse_relationships(&rels_xml);
    let sheet_refs = parse_workbook_sheets(&workbook_xml);
    if sheet_refs.is_empty() {
        return Err(AppError::unprocessable_entity(
            "xlsx workbook contains no worksheets",
        ));
    }

    let mut sheets = Vec::new();
    for (idx, (name, rid)) in sheet_refs.into_iter().enumerate() {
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
        let rows = parse_worksheet_rows(&sheet_xml, &shared_strings, &hyperlinks)?;
        sheets.push(ParsedSheet { name, rows });
    }
    if sheets.is_empty() {
        return Err(AppError::unprocessable_entity(
            "xlsx workbook contains no readable worksheets",
        ));
    }
    Ok(sheets)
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

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = find_tag_start(rest, "si") {
        rest = &rest[start..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        if rest[..tag_end].ends_with('/') {
            out.push(String::new());
            rest = &rest[tag_end + 1..];
            continue;
        }
        let body_start = tag_end + 1;
        let Some(close) = rest[body_start..].find("</si>") else {
            break;
        };
        out.push(collect_text_elements(&rest[body_start..body_start + close]));
        rest = &rest[body_start + close + 5..];
    }
    out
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

fn parse_worksheet_rows(
    xml: &str,
    shared_strings: &[String],
    rels: &HashMap<String, String>,
) -> Result<Vec<Vec<XlsxCell>>, AppError> {
    let cell_links = parse_sheet_hyperlinks(xml, rels);
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(pos) = find_tag_start(rest, "row") {
        rest = &rest[pos..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        if rest[..tag_end].ends_with('/') {
            rest = &rest[tag_end + 1..];
            continue;
        }
        let body_start = tag_end + 1;
        let Some(close) = rest[body_start..].find("</row>") else {
            break;
        };
        if rows.len() >= MAX_SHEET_ROWS {
            return Err(AppError::unprocessable_entity(
                "xlsx worksheet exceeds maximum row count",
            ));
        }
        let cells = parse_row_cells(
            &rest[body_start..body_start + close],
            shared_strings,
            &cell_links,
        );
        if cells
            .iter()
            .any(|c| !c.text.is_empty() || c.hyperlink.is_some())
        {
            rows.push(cells);
        }
        rest = &rest[body_start + close + 6..];
    }
    Ok(rows)
}

fn parse_sheet_hyperlinks(xml: &str, rels: &HashMap<String, String>) -> HashMap<String, String> {
    let mut links = HashMap::new();
    let mut rest = xml;
    while let Some(pos) = find_tag_start(rest, "hyperlink") {
        rest = &rest[pos..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=end];
        if let (Some(cell_ref), Some(rid)) = (xml_attr(tag, "ref"), xml_attr(tag, "r:id"))
            && let Some(target) = rels.get(&rid)
        {
            links.insert(cell_ref.to_ascii_uppercase(), target.clone());
        }
        rest = &rest[end + 1..];
    }
    links
}

fn parse_row_cells(
    row_body: &str,
    shared_strings: &[String],
    cell_links: &HashMap<String, String>,
) -> Vec<XlsxCell> {
    let mut cells: Vec<XlsxCell> = Vec::new();
    let mut rest = row_body;
    let mut auto_col = 0_usize;
    while let Some(pos) = find_tag_start(rest, "c") {
        rest = &rest[pos..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        let open_tag = &rest[..=tag_end];
        let cell_ref = xml_attr(open_tag, "r").unwrap_or_default();
        let col_idx = col_index_from_ref(&cell_ref).unwrap_or(auto_col);
        auto_col = col_idx + 1;
        let cell_type = xml_attr(open_tag, "t").unwrap_or_default();
        let inner = if rest[..tag_end].ends_with('/') {
            rest = &rest[tag_end + 1..];
            ""
        } else {
            let body_start = tag_end + 1;
            let Some(close) = rest[body_start..].find("</c>") else {
                break;
            };
            let body = &rest[body_start..body_start + close];
            rest = &rest[body_start + close + 4..];
            body
        };
        if col_idx >= MAX_ROW_COLS {
            continue;
        }
        let cell = decode_cell(&cell_type, inner, &cell_ref, shared_strings, cell_links);
        if cells.len() <= col_idx {
            cells.resize_with(col_idx + 1, XlsxCell::default);
        }
        cells[col_idx] = cell;
    }
    cells
}

fn decode_cell(
    cell_type: &str,
    inner: &str,
    cell_ref: &str,
    shared_strings: &[String],
    cell_links: &HashMap<String, String>,
) -> XlsxCell {
    let formula = extract_element_text(inner, "f");
    let formula_link = formula.as_deref().and_then(parse_hyperlink_formula);
    let mut hyperlink = cell_links.get(&cell_ref.to_ascii_uppercase()).cloned();
    if hyperlink.is_none()
        && let Some((url, _)) = &formula_link
    {
        hyperlink = Some(url.clone());
    }
    let mut is_numeric = false;
    let mut text = match cell_type {
        "s" => extract_element_text(inner, "v")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .and_then(|idx| shared_strings.get(idx).cloned())
            .unwrap_or_default(),
        "inlineStr" => collect_text_elements(inner),
        "str" | "e" => extract_element_text(inner, "v").unwrap_or_default(),
        "b" => match extract_element_text(inner, "v").as_deref() {
            Some("1") => "true".to_owned(),
            _ => "false".to_owned(),
        },
        _ => {
            is_numeric = true;
            extract_element_text(inner, "v").unwrap_or_default()
        }
    };
    if text.trim().is_empty()
        && let Some((url, label)) = formula_link
    {
        text = label.unwrap_or(url);
        is_numeric = false;
    }
    XlsxCell {
        text: text.trim().to_owned(),
        hyperlink,
        is_numeric,
    }
}

fn parse_hyperlink_formula(formula: &str) -> Option<(String, Option<String>)> {
    let trimmed = formula.trim().trim_start_matches('=').trim();
    if !trimmed.to_ascii_uppercase().starts_with("HYPERLINK(") {
        return None;
    }
    let args_str = trimmed.get(10..)?.trim_end().strip_suffix(')')?;
    let mut quoted = Vec::new();
    let mut chars = args_str.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            let mut val = String::new();
            while let Some(c) = chars.next() {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        let _ = chars.next();
                        val.push('"');
                    } else {
                        break;
                    }
                } else {
                    val.push(c);
                }
            }
            quoted.push(val);
        }
    }
    let url = quoted.first()?.trim().to_owned();
    if url.is_empty() {
        return None;
    }
    let label = quoted
        .get(1)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    Some((url, label))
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

fn unescape_xml(raw: &str) -> String {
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

fn col_index_from_ref(cell_ref: &str) -> Option<usize> {
    let mut col = 0_usize;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            let digit = usize::from(b.to_ascii_uppercase() - b'A') + 1;
            col = col.checked_mul(26)?.checked_add(digit)?;
        } else {
            break;
        }
    }
    saw_letter.then(|| col.saturating_sub(1))
}
