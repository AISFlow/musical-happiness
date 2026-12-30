use super::*;
use crate::file_text::{DocTableCell, DocTableRow, DocumentFormat};

#[test]
fn converts_headings_paragraphs_and_jagged_tables_into_valid_body() {
    let doc = ExtractedDocument {
        format: DocumentFormat::Docx,
        blocks: vec![
            DocBlock::Heading {
                level: 1,
                text: "개요".to_owned(),
            },
            DocBlock::Paragraph("첫째 줄\n둘째 줄".to_owned()),
            DocBlock::Table(DocTableData {
                rows: vec![
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: true,
                                colspan: 1,
                                rowspan: 2,
                                paragraphs: vec!["분류".to_owned()],
                            },
                            DocTableCell {
                                header: true,
                                colspan: 2,
                                rowspan: 1,
                                paragraphs: vec!["세부".to_owned()],
                            },
                        ],
                    },
                    // Intentionally short row: should pad the missing 3rd column.
                    DocTableRow {
                        cells: vec![DocTableCell {
                            header: false,
                            colspan: 1,
                            rowspan: 1,
                            paragraphs: vec!["A".to_owned()],
                        }],
                    },
                ],
            }),
        ],
    };

    let body = document_to_body(&doc)
        .expect("valid body")
        .expect("non-empty body");
    let content = body.document()["content"].as_array().expect("doc content");
    assert_eq!(content.len(), 3);
    assert_eq!(content[0]["type"], "heading");
    assert_eq!(content[0]["attrs"]["level"], 1);
    assert_eq!(content[1]["type"], "paragraph");
    assert_eq!(content[1]["content"][1]["type"], "hardBreak");
    assert_eq!(content[2]["type"], "table");
    let grid = TableGrid::of(&content[2]).expect("valid grid");
    assert!(grid.is_filled());
    assert_eq!(grid.width(), 3);
}

#[test]
fn degrades_oversized_tables_past_editor_limits_to_paragraphs() {
    let wide_cells: Vec<DocTableCell> = (0..25)
        .map(|i| DocTableCell {
            header: false,
            colspan: 1,
            rowspan: 1,
            paragraphs: vec![format!("C{i}")],
        })
        .collect();
    let doc = ExtractedDocument {
        format: DocumentFormat::Hwpx,
        blocks: vec![DocBlock::Table(DocTableData {
            rows: vec![DocTableRow { cells: wide_cells }],
        })],
    };

    let body = document_to_body(&doc)
        .expect("degrades cleanly")
        .expect("non-empty");
    let content = body.document()["content"].as_array().expect("content");
    assert_eq!(content[0]["type"], "paragraph");
    assert!(body.text().contains("C0 | C1"));
    assert!(body.text().contains("C24"));
}

#[test]
fn derives_title_from_explicit_or_filename_stem() {
    assert_eq!(
        derive_import_title(Some("  직접 제목  "), "file.hwp"),
        "직접 제목"
    );
    assert_eq!(
        derive_import_title(Some("   "), "2026_회의록.hwpx"),
        "2026_회의록"
    );
    assert_eq!(derive_import_title(None, "docs/주간보고.DOCX"), "주간보고");
    assert_eq!(derive_import_title(None, "C:\\tmp\\안내문.hwp"), "안내문");
    let nfd_file = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}.hwpx";
    assert_eq!(
        derive_import_title(None, nfd_file),
        "회의록",
        "NFD filename stem normalizes to NFC"
    );
    let nfd_title = "  \u{110E}\u{1169}\u{110B}\u{1161}\u{11AB}  ";
    assert_eq!(
        derive_import_title(Some(nfd_title), "ignored.hwp"),
        "초안",
        "explicit NFD title normalizes to NFC"
    );
}

#[test]
fn fallback_paragraphs_preserve_empty_columns_and_skip_blank_rows() {
    let make_row = |values: &[&str]| DocTableRow {
        cells: values
            .iter()
            .map(|val| DocTableCell {
                header: false,
                colspan: 1,
                rowspan: 1,
                paragraphs: if val.is_empty() {
                    Vec::new()
                } else {
                    vec![(*val).to_owned()]
                },
            })
            .collect(),
    };
    let mut header: Vec<String> = (0..22).map(|i| format!("H{i}")).collect();
    let header_refs: Vec<&str> = header.iter_mut().map(|s| s.as_str()).collect();
    let mut sparse = vec![""; 22];
    sparse[0] = "0";
    sparse[2] = "2";
    sparse[3] = "3";
    let blank = vec![""; 22];

    let doc = ExtractedDocument {
        format: DocumentFormat::Docx,
        blocks: vec![DocBlock::Table(DocTableData {
            rows: vec![make_row(&header_refs), make_row(&sparse), make_row(&blank)],
        })],
    };
    let body = document_to_body(&doc)
        .expect("degrades cleanly")
        .expect("non-empty");
    let content = body.document()["content"].as_array().expect("content");
    // Blank row is omitted while empty cells inside a non-blank row keep separators.
    assert_eq!(content.len(), 2);
    let row1_text = content[1]["content"][0]["text"].as_str().expect("row text");
    assert!(
        row1_text.starts_with("0 |  | 2 | 3"),
        "expected preserved empty column slot, got: {row1_text}"
    );
}

#[test]
fn converts_hwp_trailing_rowspan_rows_and_literal_script_text() {
    let doc = ExtractedDocument {
        format: DocumentFormat::Hwp,
        blocks: vec![
            DocBlock::Paragraph("<script>alert(1)</script>".to_owned()),
            DocBlock::Table(DocTableData {
                rows: vec![
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 3,
                                paragraphs: vec!["병합".to_owned()],
                            },
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["1행".to_owned()],
                            },
                        ],
                    },
                    DocTableRow {
                        cells: vec![DocTableCell {
                            header: false,
                            colspan: 1,
                            rowspan: 2,
                            paragraphs: vec!["2-3행".to_owned()],
                        }],
                    },
                    // Row 2 is fully covered by rowspans from rows 0 and 1.
                    DocTableRow { cells: Vec::new() },
                ],
            }),
        ],
    };

    let body = document_to_body(&doc)
        .expect("valid body")
        .expect("non-empty body");
    let content = body.document()["content"].as_array().expect("content");
    assert_eq!(content[0]["content"][0]["type"], "text");
    assert_eq!(
        content[0]["content"][0]["text"],
        "<script>alert(1)</script>"
    );
    assert!(content[0]["content"][0].get("marks").is_none());

    let table = &content[1];
    assert_eq!(table["type"], "table");
    let rows = table["content"].as_array().expect("rows");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["content"][0]["attrs"]["rowspan"], 3);
    assert_eq!(rows[1]["content"][0]["attrs"]["rowspan"], 2);
    assert!(rows[2].get("content").is_none());
    let grid = TableGrid::of(table).expect("valid grid");
    assert!(grid.is_filled());
    assert_eq!(grid.width(), 2);
}
