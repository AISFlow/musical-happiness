//! The rows and cells of a worksheet's XML: what each cell shows, by its type, and the
//! column its reference names.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::is_web_url;

use super::links::{parse_hyperlink_formula, parse_sheet_hyperlinks};
use super::{
    MAX_ROW_COLS, MAX_SHEET_ROWS, Shared, XlsxCell, charge, check_cell_chars,
    collect_text_elements, extract_element_text, find_tag_start, xml_attr,
};
use crate::error::AppError;

pub(super) fn parse_worksheet_rows(
    xml: &str,
    shared: &Shared<'_>,
    budget: &mut usize,
) -> Result<Vec<Vec<XlsxCell>>, AppError> {
    let cell_links = parse_sheet_hyperlinks(xml, shared.rels, budget)?;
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
            shared.strings,
            &cell_links,
            budget,
        )?;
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

fn parse_row_cells(
    row_body: &str,
    shared_strings: &[Arc<str>],
    cell_links: &HashMap<String, Arc<str>>,
    budget: &mut usize,
) -> Result<Vec<XlsxCell>, AppError> {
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
        auto_col = col_idx.saturating_add(1);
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
        let cell = decode_cell(&cell_type, inner, &cell_ref, shared_strings, cell_links)?;
        // Every cell is charged what it holds, the cells a gap fills in included: a
        // shared string is charged each time a cell shows it.
        let held = cell.text.len() + cell.hyperlink.as_deref().map_or(0, str::len);
        let new_cells = (col_idx + 1).saturating_sub(cells.len());
        charge(budget, held + new_cells * size_of::<XlsxCell>())?;
        if cells.len() <= col_idx {
            cells.resize_with(col_idx + 1, XlsxCell::default);
        }
        cells[col_idx] = cell;
    }
    Ok(cells)
}

fn decode_cell(
    cell_type: &str,
    inner: &str,
    cell_ref: &str,
    shared_strings: &[Arc<str>],
    cell_links: &HashMap<String, Arc<str>>,
) -> Result<XlsxCell, AppError> {
    let formula = extract_element_text(inner, "f");
    let formula_link = formula.as_deref().and_then(parse_hyperlink_formula);
    let mut hyperlink = cell_links.get(&cell_ref.to_ascii_uppercase()).cloned();
    if hyperlink.is_none()
        && let Some((url, _)) = &formula_link
        && is_web_url(url)
    {
        hyperlink = Some(Arc::from(url.as_str()));
    }
    if cell_type == "s" {
        let shared = extract_element_text(inner, "v")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .and_then(|idx| shared_strings.get(idx).cloned())
            .unwrap_or_default();
        return Ok(XlsxCell {
            text: shared,
            hyperlink,
            is_numeric: false,
        });
    }
    let mut is_numeric = false;
    let mut text = match cell_type {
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
    check_cell_chars(&text)?;
    Ok(XlsxCell {
        text: Arc::from(text.trim()),
        hyperlink,
        is_numeric,
    })
}

fn col_index_from_ref(cell_ref: &str) -> Option<usize> {
    let mut col = 0_usize;
    let mut saw_letter = false;
    for b in cell_ref.bytes().take_while(u8::is_ascii_alphabetic) {
        saw_letter = true;
        let digit = usize::from(b.to_ascii_uppercase() - b'A') + 1;
        col = col.saturating_mul(26).saturating_add(digit);
        if col > MAX_ROW_COLS {
            return Some(MAX_ROW_COLS);
        }
    }
    saw_letter.then(|| col.saturating_sub(1))
}
