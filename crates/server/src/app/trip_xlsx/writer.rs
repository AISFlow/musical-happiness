//! A small `.xlsx` writer: sheets of text and number cells, as inline strings and plain
//! values, with no formula. A text a spreadsheet would read as a formula, or as the start
//! of one (`=`, `+`, `-`, `@`, a tab, a carriage return), is written after an apostrophe
//! ([`escape_formula`]), which the importer takes away again ([`unescape_formula`]).

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::{SimpleFileOptions, ZipWriter};

use fvoci_model::{Block, TripNote, TripSeedLanguage, TripSettings, seed_trip_notes};

use super::{money_rows, note_rows};
use crate::error::AppError;

/// The sheet of help, which the importer does not read.
pub(super) const GUIDE_SHEET: &str = "00_안내";

/// What the sheet of help says, a row a line.
const GUIDE_LINES: [&str; 14] = [
    "FVOCI 여행 양식 · FVOCI trip workbook",
    "",
    "1_일정_노트: 첫 칸(구분/날짜)에 개요, 날짜(2026-07-10), Day, 후보를 쓴 줄이 노트를 시작합니다. 그 줄의 '장소 또는 내용'이 노트 제목입니다.",
    "  그 아래 첫 칸이 빈 줄 하나가 노트의 한 줄입니다: 시각(09:00), 장소 또는 내용, 지도 링크나 좌표(35.6586, 139.7454), 체크(Y/N이면 체크리스트), 메모.",
    "2_경비_정산: 위의 설정(여행 이름, 시작일, 종료일, 기준 통화, 여행 통화, 환율 JPY=9.1, 예산), '동행자' 아래 동행자, '날짜 | 내역 | …' 아래 경비.",
    "  금액은 그 통화의 단위로(1234.50), 결제자와 분담 상세는 동행자 이름으로 씁니다: 균등은 'A; B', 금액 지정은 'A=10.00; B=5.00'.",
    "  빈칸 규칙: 빈 줄과 구조화 칸(날짜·통화·분류·결제자·분담·지도·체크)의 '-'는 비워 둔 것으로 처리합니다. 새 여행은 빈 시작일·종료일을 일정 날짜에서 추론하고, 기존 여행 덮어쓰기에서 빈칸/'-'는 해당 설정을 비우며 행을 빼면 기존 값을 유지합니다. 경비의 날짜·통화·분류·분담은 비워 둘 수 있고, 내역을 비우면 분류·메모로 채워 안내합니다.",
    "",
    "1_일정_노트: a row whose first cell is 개요/overview, a date, Day or 후보/Plan B starts a note; its third cell is the note's title.",
    "  Each row below it with an empty first cell is a line of the note: time, place or text, map link or coordinates, check (Y/N makes a checklist), memo.",
    "2_경비_정산: the settings first, travelers under '동행자', expenses under the '날짜 | 내역 | …' header; amounts in the currency's units.",
    "  Blank cells: empty rows and '-' in structured cells (date, currency, category, payer, split, map, check) act as blank. New trips infer blank dates from dated notes; on replace, blank/'-' clears that setting row while omitting the row keeps it. Expense date/currency/category/split have defaults, and a blank title uses category or memo with a notice.",
    "",
    "가져오기는 이 안내 시트를 읽지 않습니다 · Importing never reads this sheet.",
];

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
    let guide = GUIDE_LINES
        .iter()
        .map(|line| vec![Cell::text(*line)])
        .collect();
    write_workbook(&[
        Sheet {
            name: GUIDE_SHEET.to_owned(),
            widths: vec![120],
            rows: guide,
        },
        Sheet {
            name: note_rows::SHEET_NAME.to_owned(),
            widths: vec![14, 8, 36, 32, 10, 30],
            rows: notes,
        },
        Sheet {
            name: money_rows::SHEET_NAME.to_owned(),
            widths: vec![16, 24, 10, 12, 14, 8, 12, 28, 30],
            rows: money,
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
#[derive(Debug, Clone, Default)]
pub(super) struct Sheet {
    pub(super) name: String,
    pub(super) widths: Vec<u16>,
    pub(super) rows: Vec<Vec<Cell>>,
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

fn sheet_xml(sheet: &Sheet) -> String {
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
        let _ = write!(xml, "<row r=\"{number}\">");
        for (col_index, cell) in row.iter().enumerate() {
            let reference = format!("{}{number}", column_name(col_index));
            match cell {
                Cell::Empty => {}
                Cell::Text(text) => {
                    let _ = write!(
                        xml,
                        "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">"
                    );
                    push_xml_text(&mut xml, &escape_formula(text));
                    xml.push_str("</t></is></c>");
                }
                Cell::Number(value) => {
                    let _ = write!(xml, "<c r=\"{reference}\"><v>");
                    push_xml_text(&mut xml, value);
                    xml.push_str("</v></c>");
                }
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

/// The parts of a workbook of `sheets`, by their paths in the archive.
fn parts(sheets: &[Sheet]) -> Vec<(String, String)> {
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types \
         xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>",
    );
    let mut book = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook \
         xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships \
         xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut out = Vec::with_capacity(sheets.len() + 4);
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
        ],
    );
    out
}

/// The `.xlsx` archive of `sheets`.
///
/// # Errors
///
/// Returns an internal error if the archive cannot be written.
pub(super) fn write_workbook(sheets: &[Sheet]) -> Result<Vec<u8>, AppError> {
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
