//! A small `.xlsx` writer: sheets of text and number cells, as inline strings and plain
//! values, with no formula. A text a spreadsheet would read as a formula, or as the start
//! of one (`=`, `+`, `-`, `@`, a tab, a carriage return), is written after an apostrophe
//! ([`escape_formula`]), which the importer takes away again ([`unescape_formula`]).

mod guide;
mod styles;

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::{SimpleFileOptions, ZipWriter};

use fvoci_model::{Block, TripNote, TripSeedLanguage, TripSettings, seed_trip_notes};

#[cfg(test)]
pub(super) use self::guide::GUIDE_SHEET;
#[cfg(test)]
use self::styles::plain_row;
use self::styles::{Style, styled_money_rows, styled_notes_rows};
use super::{money_rows, note_rows};
use crate::error::AppError;

/// The template: the sheet of help, an overview, one day and the Plan B, and the money
/// sheet's settings, travelers and expenses headers.
///
/// # Errors
///
/// Returns an internal error if the archive cannot be written.
pub fn trip_template_xlsx() -> Result<Vec<u8>, AppError> {
    let seeds = seed_trip_notes(None, None, TripSeedLanguage::Korean);
    let notes: Vec<TripNote> = seeds
        .into_iter()
        .map(|seed| {
            TripNote::from(Block {
                title: seed.title,
                fields: fvoci_model::note_field_map(seed.section_kind, seed.day_date.as_deref()),
                body: seed.body,
                ..Block::default()
            })
        })
        .collect();
    let mut note_sheet = note_rows::export_rows(&notes);
    let day = note_sheet
        .iter()
        .position(|row| row.first() == Some(&Cell::text("Day")))
        .map_or(note_sheet.len(), |at| at + 1);
    note_sheet.insert(
        day,
        vec![
            Cell::Empty,
            Cell::text("09:00"),
            Cell::text("도쿄 타워"),
            Cell::text("35.6586, 139.7454"),
            Cell::Empty,
            Cell::text("입장권 예매"),
        ],
    );
    let settings = TripSettings::default();
    let money = money_rows::export_rows("", &settings, &[], &[]);
    workbook_of(note_sheet, money)
}

/// A workbook of the sheet of help and the two sheets of `notes` and `money` rows.
pub(super) fn workbook_of(
    notes: Vec<Vec<Cell>>,
    money: Vec<Vec<Cell>>,
) -> Result<Vec<u8>, AppError> {
    write_styled_workbook(&[
        guide::guide_sheet(),
        StyledSheet {
            name: note_rows::SHEET_NAME.to_owned(),
            widths: vec![14, 8, 36, 32, 10, 30],
            rows: styled_notes_rows(notes),
            merges: Vec::new(),
        },
        StyledSheet {
            name: money_rows::SHEET_NAME.to_owned(),
            widths: vec![16, 24, 10, 12, 14, 8, 12, 28, 30],
            rows: styled_money_rows(money),
            merges: Vec::new(),
        },
    ])
}

/// One cell of a sheet.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Cell {
    /// Nothing.
    Empty,
    /// Text, written as an inline string.
    Text(String),
    /// A number, written as its decimal text.
    Number(String),
}

impl Cell {
    /// Text, or nothing if it is empty.
    pub(super) fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        if text.is_empty() {
            Self::Empty
        } else {
            Self::Text(text)
        }
    }
}

/// One sheet: its name, the widths of its columns (in characters) and its rows.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(super) struct Sheet {
    pub(super) name: String,
    pub(super) widths: Vec<u16>,
    pub(super) rows: Vec<Vec<Cell>>,
}

/// A cell paired with its `<cellXfs>` style index.
struct StyledCell {
    cell: Cell,
    style: Style,
}

impl StyledCell {
    const fn new(cell: Cell, style: Style) -> Self {
        Self { cell, style }
    }
}

/// A row of styled cells and an optional explicit row height (`ht`).
#[derive(Default)]
struct StyledRow {
    cells: Vec<StyledCell>,
    height: Option<u16>,
}

/// A worksheet with column widths, styled rows, and optional merged cell ranges.
struct StyledSheet {
    name: String,
    widths: Vec<u16>,
    rows: Vec<StyledRow>,
    merges: Vec<String>,
}

/// The characters a text may not start with as a spreadsheet reads it.
const FORMULA_STARTS: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// `text` as a cell holds it: after an apostrophe if it starts as a formula does, or
/// with an apostrophe already (so that taking one away gives `text` back).
pub(super) fn escape_formula(text: &str) -> String {
    let first = text.chars().next();
    let starts_as_formula = first.is_some_and(|ch| FORMULA_STARTS.contains(&ch));
    let rest = text.get(1..).unwrap_or_default();
    let starts_escaped =
        first == Some('\'') && (rest.starts_with(FORMULA_STARTS) || rest.starts_with('\''));
    if starts_as_formula || starts_escaped {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

/// What a cell's text was before [`escape_formula`].
pub(super) fn unescape_formula(text: &str) -> &str {
    match text.strip_prefix('\'') {
        Some(rest) if rest.starts_with(FORMULA_STARTS) || rest.starts_with('\'') => rest,
        _ => text,
    }
}

/// The column letters of the 0-based `index` (`A`, …, `Z`, `AA`, …).
fn column_name(mut index: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + u8::try_from(index % 26).unwrap_or(0));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

fn push_xml_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(ch),
            ch if ch.is_control() => {}
            ch => out.push(ch),
        }
    }
}

fn write_cell_xml(xml: &mut String, reference: &str, styled: &StyledCell) {
    match &styled.cell {
        Cell::Empty => {
            if styled.style != Style::Normal {
                let _ = write!(xml, "<c r=\"{reference}\" s=\"{}\"/>", styled.style.index());
            }
        }
        Cell::Text(text) => {
            if styled.style == Style::Normal {
                let _ = write!(
                    xml,
                    "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">"
                );
            } else {
                let _ = write!(
                    xml,
                    "<c r=\"{reference}\" s=\"{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">",
                    styled.style.index()
                );
            }
            push_xml_text(xml, &escape_formula(text));
            xml.push_str("</t></is></c>");
        }
        Cell::Number(value) => {
            if styled.style == Style::Normal {
                let _ = write!(xml, "<c r=\"{reference}\"><v>");
            } else {
                let _ = write!(
                    xml,
                    "<c r=\"{reference}\" s=\"{}\"><v>",
                    styled.style.index()
                );
            }
            push_xml_text(xml, value);
            xml.push_str("</v></c>");
        }
    }
}

fn sheet_xml(sheet: &StyledSheet) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet \
         xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    );
    if !sheet.widths.is_empty() {
        xml.push_str("<cols>");
        for (index, width) in sheet.widths.iter().enumerate() {
            let at = index + 1;
            let _ = write!(
                xml,
                "<col min=\"{at}\" max=\"{at}\" width=\"{width}\" customWidth=\"1\"/>"
            );
        }
        xml.push_str("</cols>");
    }
    xml.push_str("<sheetData>");
    for (row_index, row) in sheet.rows.iter().enumerate() {
        let number = row_index + 1;
        if let Some(height) = row.height {
            let _ = write!(
                xml,
                "<row r=\"{number}\" ht=\"{height}\" customHeight=\"1\">"
            );
        } else {
            let _ = write!(xml, "<row r=\"{number}\">");
        }
        for (col_index, cell) in row.cells.iter().enumerate() {
            let reference = format!("{}{number}", column_name(col_index));
            write_cell_xml(&mut xml, &reference, cell);
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData>");
    if !sheet.merges.is_empty() {
        let _ = write!(xml, "<mergeCells count=\"{}\">", sheet.merges.len());
        for range in &sheet.merges {
            xml.push_str("<mergeCell ref=\"");
            push_xml_text(&mut xml, range);
            xml.push_str("\"/>");
        }
        xml.push_str("</mergeCells>");
    }
    xml.push_str("</worksheet>");
    xml
}

/// The parts of a workbook of `sheets`, by their paths in the archive.
fn parts(sheets: &[StyledSheet]) -> Vec<(String, String)> {
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types \
         xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    let mut book = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook \
         xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <workbookPr/><sheets>",
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships \
         xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut out = Vec::with_capacity(sheets.len() + 5);
    for (index, sheet) in sheets.iter().enumerate() {
        let number = index + 1;
        let _ = write!(
            types,
            "<Override PartName=\"/xl/worksheets/sheet{number}.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
        book.push_str("<sheet name=\"");
        push_xml_text(&mut book, &sheet.name);
        let _ = write!(book, "\" sheetId=\"{number}\" r:id=\"rId{number}\"/>");
        let _ = write!(
            rels,
            "<Relationship Id=\"rId{number}\" \
             Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" \
             Target=\"worksheets/sheet{number}.xml\"/>"
        );
        out.push((format!("xl/worksheets/sheet{number}.xml"), sheet_xml(sheet)));
    }
    rels.push_str(
        "<Relationship Id=\"rIdStyles\" \
         Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" \
         Target=\"styles.xml\"/>",
    );
    types.push_str("</Types>");
    book.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");
    let root = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships \
                xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                <Relationship Id=\"rId1\" \
                Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
                Target=\"xl/workbook.xml\"/></Relationships>";
    out.splice(
        0..0,
        [
            ("[Content_Types].xml".to_owned(), types),
            ("_rels/.rels".to_owned(), root.to_owned()),
            ("xl/workbook.xml".to_owned(), book),
            ("xl/_rels/workbook.xml.rels".to_owned(), rels),
            ("xl/styles.xml".to_owned(), styles::STYLES_XML.to_owned()),
        ],
    );
    out
}

/// The `.xlsx` archive of plain `sheets`.
///
/// # Errors
///
/// Returns an internal error if the archive cannot be written.
#[cfg(test)]
pub(super) fn write_workbook(sheets: &[Sheet]) -> Result<Vec<u8>, AppError> {
    let styled: Vec<StyledSheet> = sheets
        .iter()
        .map(|sheet| StyledSheet {
            name: sheet.name.clone(),
            widths: sheet.widths.clone(),
            rows: sheet.rows.iter().cloned().map(plain_row).collect(),
            merges: Vec::new(),
        })
        .collect();
    write_styled_workbook(&styled)
}

fn write_styled_workbook(sheets: &[StyledSheet]) -> Result<Vec<u8>, AppError> {
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let options = SimpleFileOptions::default();
    for (path, body) in parts(sheets) {
        zip.start_file(path, options).map_err(AppError::internal)?;
        zip.write_all(body.as_bytes()).map_err(AppError::internal)?;
    }
    zip.finish().map_err(AppError::internal)?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_is_written_as_text_and_read_back_as_it_was() {
        for text in [
            "=1+1", "+82 10", "-3", "@SUM(A1)", "\tx", "'=x", "'' ok", "plain", "",
        ] {
            assert_eq!(unescape_formula(&escape_formula(text)), text, "{text:?}");
        }
        assert_eq!(escape_formula("=HYPERLINK(\"x\")"), "'=HYPERLINK(\"x\")");
        assert_eq!(escape_formula("'=x"), "''=x");
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
    }
}
