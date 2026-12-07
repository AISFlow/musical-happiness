//! The workbook's cases: what a workbook becomes, what it is refused or warned for,
//! and that a trip written and read again is the same trip.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::{SimpleFileOptions, ZipWriter};

use super::*;

fn build_test_xlsx(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (name, body) in entries {
            zw.start_file(*name, opts).expect("start entry");
            zw.write_all(body).expect("write entry");
        }
        zw.finish().expect("finish zip");
    }
    cursor.into_inner()
}

/// A workbook of `sheets` (name, worksheet XML) and the shared strings `shared`.
fn workbook(sheets: &[(&str, String)], shared: &str) -> Vec<u8> {
    let mut book = String::from("<workbook><sheets>");
    let mut rels = String::from("<Relationships>");
    for (i, (name, _)) in sheets.iter().enumerate() {
        let n = i + 1;
        write!(
            book,
            "<sheet name=\"{name}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"
        )
        .expect("a String takes it");
        write!(
            rels,
            "<Relationship Id=\"rId{n}\" Target=\"worksheets/sheet{n}.xml\"/>"
        )
        .expect("a String takes it");
    }
    book.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");
    let paths: Vec<String> = (1..=sheets.len())
        .map(|n| format!("xl/worksheets/sheet{n}.xml"))
        .collect();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("xl/workbook.xml", book.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/sharedStrings.xml", shared.as_bytes()),
    ];
    for (path, (_, xml)) in paths.iter().zip(sheets) {
        entries.push((path.as_str(), xml.as_bytes()));
    }
    build_test_xlsx(&entries)
}

/// A worksheet whose rows are the inline-string cells of `rows`.
fn inline_sheet(rows: &[&[&str]]) -> String {
    let mut xml = String::from("<worksheet><sheetData>");
    for (r, cells) in rows.iter().enumerate() {
        write!(xml, "<row r=\"{}\">", r + 1).expect("a String takes it");
        for cell in *cells {
            write!(xml, "<c t=\"inlineStr\"><is><t>{cell}</t></is></c>")
                .expect("a String takes it");
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

/// A worksheet of `rows` rows of 64 cells, each showing shared string 0.
fn shared_bomb_sheet(rows: usize) -> String {
    let row: String = "<c t=\"s\"><v>0</v></c>".repeat(64);
    let mut xml = String::from("<worksheet><sheetData>");
    for r in 0..rows {
        write!(xml, "<row r=\"{}\">{row}</row>", r + 1).expect("a String takes it");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

pub(super) fn parse(bytes: &[u8]) -> Result<ParsedWorkbook, AppError> {
    parse_workbook(
        bytes,
        "Fallback",
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::New,
    )
}

#[test]
fn rejects_invalid_or_zip_bomb_payload_with_422() {
    let bad = parse(b"not a zip");
    assert_eq!(bad.err().map(|e| e.status()), Some(422), "non-zip 422");

    let huge = vec![b' '; 40 * 1024 * 1024];
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("xl/workbook.xml", opts).expect("wb");
        zw.write_all(b"<workbook><sheets><sheet name=\"S1\" r:id=\"rId1\"/></sheets></workbook>")
            .expect("wb");
        zw.start_file("xl/sharedStrings.xml", opts).expect("ss");
        zw.write_all(&huge).expect("huge");
        zw.finish().expect("finish");
    }
    let bomb = parse(&cursor.into_inner());
    assert_eq!(bomb.err().map(|e| e.status()), Some(422), "zip bomb 422");
}

#[test]
fn one_long_shared_string_shown_by_many_cells_is_refused_not_copied() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "가".repeat(30_000));
    let bytes = workbook(&[("일정", shared_bomb_sheet(200))], &shared);
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "12,800 cells of 90 KB each go past the budget"
    );
}

#[test]
fn a_shared_string_table_of_millions_of_empty_entries_is_refused() {
    // 6.6 million `<si/>`: 33 MB of XML, under the 32 MiB the archive may decompress to,
    // which held one slot each would cost hundreds of MiB.
    let mut shared = String::with_capacity(6_600_000 * 5 + 16);
    shared.push_str("<sst>");
    for _ in 0..6_600_000 {
        shared.push_str("<si/>");
    }
    shared.push_str("</sst>");
    let book =
        r#"<workbook><sheets><sheet name="일정" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let sheet = inline_sheet(&[&["날짜", "제목"]]);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        // The best level: at the default level the backend of `flate2` decides how
        // small 33 MB of repetition gets (miniz_oxide 48 KB, zlib-rs 160 KB).
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(9));
        for (name, body) in [
            ("xl/workbook.xml", book.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/sharedStrings.xml", shared.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ] {
            zw.start_file(name, opts).expect("start entry");
            zw.write_all(body).expect("write entry");
        }
        zw.finish().expect("finish zip");
    }
    drop(shared);
    let bytes = cursor.into_inner();
    assert!(
        bytes.len() < 64 * 1024,
        "a small upload: {} bytes",
        bytes.len()
    );
    let refused = parse(&bytes).err().expect("refused");
    assert_eq!(refused.status(), 422, "unprocessable");
    assert_eq!(
        refused.body().detail,
        "xlsx cells exceed the safe size limit",
        "refused by the budget, not by the decompression cap"
    );
}

#[test]
fn a_cell_longer_than_excel_allows_is_refused() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "x".repeat(32_768));
    let bytes = workbook(&[("일정", shared_bomb_sheet(1))], &shared);
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "shared string"
    );

    let title = "x".repeat(50_000);
    let sheet = inline_sheet(&[&["날짜", "제목"], &["2026-08-01", &title]]);
    let bytes = workbook(&[("일정", sheet)], "<sst/>");
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "50k-char title"
    );
}

#[test]
fn a_sheet_the_importer_does_not_read_is_not_parsed() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "가".repeat(30_000));
    let bytes = workbook(&[("Scratch", shared_bomb_sheet(200))], &shared);
    let parsed = parse(&bytes).expect("the unread sheet costs nothing");
    assert_eq!(
        parsed.warnings,
        ["skipped unrecognized sheet: Scratch"],
        "named, not parsed"
    );
}

#[test]
fn more_than_64_sheets_are_refused() {
    let sheets: Vec<(String, String)> = (0..65)
        .map(|i| (format!("S{i}"), inline_sheet(&[&["x"]])))
        .collect();
    let refs: Vec<(&str, String)> = sheets
        .iter()
        .map(|(name, xml)| (name.as_str(), xml.clone()))
        .collect();
    let bytes = workbook(&refs, "<sst/>");
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "65 sheets"
    );
}
