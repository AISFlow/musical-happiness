//! The links of a workbook's cells: an address many cells name is held once.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::sync::Arc;

use zip::write::{SimpleFileOptions, ZipWriter};

use super::ooxml::read_workbook_sheets;

/// A workbook of one sheet whose `cells` cells of row 1 all link to one long address.
fn linked_workbook(cells: usize) -> Vec<u8> {
    let address = format!("https://example.com/{}", "a".repeat(64 * 1024));
    let mut row = String::new();
    let mut links = String::new();
    for column in 0..cells {
        let cell = format!(
            "{}1",
            char::from(b'A' + u8::try_from(column).expect("a column"))
        );
        write!(row, "<c r=\"{cell}\" t=\"inlineStr\"><is><t>x</t></is></c>").expect("a cell");
        write!(links, "<hyperlink ref=\"{cell}\" r:id=\"rIdLink\"/>").expect("a link");
    }
    let sheet = format!(
        "<worksheet><sheetData><row r=\"1\">{row}</row></sheetData>\
         <hyperlinks>{links}</hyperlinks></worksheet>"
    );
    let entries: [(&str, String); 4] = [
        (
            "xl/workbook.xml",
            "<workbook><sheets><sheet name=\"Plan\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
                .to_owned(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"rId1\" Target=\"worksheets/sheet1.xml\"/>\
             </Relationships>"
                .to_owned(),
        ),
        ("xl/worksheets/sheet1.xml", sheet),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            format!(
                "<Relationships><Relationship Id=\"rIdLink\" Target=\"{address}\" \
                 TargetMode=\"External\"/></Relationships>"
            ),
        ),
    ];
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    for (name, body) in entries {
        zip.start_file(name, SimpleFileOptions::default())
            .expect("an entry");
        zip.write_all(body.as_bytes()).expect("its bytes");
    }
    zip.finish().expect("the archive");
    cursor.into_inner()
}

#[test]
fn cells_that_link_to_one_address_share_it() {
    let book = read_workbook_sheets(&linked_workbook(20), |_| true).expect("a workbook");
    let links: Vec<Arc<str>> = book.sheets[0].rows[0]
        .iter()
        .filter_map(|cell| cell.hyperlink.clone())
        .collect();
    assert_eq!(links.len(), 20, "every cell keeps its link");
    assert!(
        links.iter().all(|link| Arc::ptr_eq(link, &links[0])),
        "the address is made once, not once a cell"
    );
}
