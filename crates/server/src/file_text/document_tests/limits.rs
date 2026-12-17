//! Encryption, corruption, decompression-bomb, and incremental cell/row budget tests.

use crate::file_text::fixtures::{
    DocPiece, DocProtection, DocTable, build_cfb_v3, build_doc, build_docx,
    build_encrypted_docx_cfb, build_encrypted_hwpx, build_hwp, build_hwpx_with_parts, build_zip,
};
use crate::file_text::{DocBlock, ExtractDocumentError, extract_document};

#[test]
fn encrypted_documents_are_explicitly_rejected() {
    let encrypted_docx = build_encrypted_docx_cfb();
    assert_eq!(
        extract_document(&encrypted_docx),
        Err(ExtractDocumentError::Encrypted)
    );

    let encrypted_hwpx = build_encrypted_hwpx();
    assert_eq!(
        extract_document(&encrypted_hwpx),
        Err(ExtractDocumentError::Encrypted)
    );

    // HWP password (bit 1), distribution (bit 2), DRM (bit 4).
    for flag in [1 << 1, 1 << 2, 1 << 4, 1 << 8] {
        let encrypted_hwp = build_hwp(1 | flag, &[b"ignored"]);
        assert_eq!(
            extract_document(&encrypted_hwp),
            Err(ExtractDocumentError::Encrypted),
            "HWP flag {flag:#x} must be rejected as Encrypted"
        );
    }
}

#[test]
fn unsupported_corrupt_and_bomb_inputs_return_typed_errors() {
    assert_eq!(
        extract_document(b"plain text file"),
        Err(ExtractDocumentError::UnsupportedFormat)
    );
    let plain_zip = build_zip(&[("notes.txt", b"hello")]);
    assert_eq!(
        extract_document(&plain_zip),
        Err(ExtractDocumentError::UnsupportedFormat)
    );
    // Legacy Word .doc is unsupported for structured wiki import.
    let legacy_doc = build_doc(
        &[DocPiece::Cp1252(b"legacy")],
        DocTable::Table0,
        DocProtection::Plain,
    );
    assert_eq!(
        extract_document(&legacy_doc),
        Err(ExtractDocumentError::UnsupportedFormat)
    );

    // Corrupt ZIP with PK signature.
    assert_eq!(
        extract_document(b"PK\x03\x04truncated-garbage"),
        Err(ExtractDocumentError::Corrupt)
    );
    // Corrupt DOCX with unclosed XML tags.
    let broken_docx = build_docx("<w:document><w:body><w:p><w:r><w:t>cut", &[]);
    assert_eq!(
        extract_document(&broken_docx),
        Err(ExtractDocumentError::Corrupt)
    );
    // Corrupt HWP with bad deflate bytes in Section0.
    let mut header = vec![0_u8; 256];
    header[..17].copy_from_slice(b"HWP Document File");
    header[36..40].copy_from_slice(&1_u32.to_le_bytes());
    let broken_hwp = build_cfb_v3(
        &[("FileHeader", header.as_slice())],
        Some(("BodyText", &[("Section0", &[0xFF, 0xFE, 0xFD, 0xFC])])),
    );
    assert_eq!(
        extract_document(&broken_hwp),
        Err(ExtractDocumentError::Corrupt)
    );

    // ZIP decompression bomb: 40 MiB of spaces inside word/document.xml compresses tiny
    // but exceeds MAX_UNPACKED_BYTES (32 MiB).
    let mut bomb_xml = String::from(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>"#,
    );
    bomb_xml.push_str(&" ".repeat(34 * 1024 * 1024));
    bomb_xml.push_str("</w:t></w:r></w:p></w:body></w:document>");
    let bomb_docx = build_docx(&bomb_xml, &[]);
    assert_eq!(
        extract_document(&bomb_docx),
        Err(ExtractDocumentError::LimitsExceeded)
    );
}

#[test]
fn docx_caps_vmerge_width_under_huge_grid_span_without_oom() {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr>"#,
    );
    xml.push_str(
        r#"<w:tc><w:tcPr><w:gridSpan w:val="1000"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>first</w:t></w:r></w:p></w:tc>"#,
    );
    let empty_wide = r#"<w:tc><w:tcPr><w:gridSpan w:val="1000"/><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc>"#;
    for _ in 1..20_000 {
        xml.push_str(empty_wide);
    }
    let ok_docx = build_docx(&format!("{xml}</w:tr></w:tbl></w:body></w:document>"), &[]);
    let extracted = extract_document(&ok_docx).expect("20k wide cells must stay bounded");
    let [DocBlock::Table(table)] = extracted.blocks.as_slice() else {
        panic!("expected single table block, got {:?}", extracted.blocks);
    };
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].cells.len(), 20_000);
    assert_eq!(table.rows[0].cells[0].paragraphs, vec!["first".to_owned()]);

    // One additional cell pushes past MAX_DOC_TABLE_CELLS (20,000) immediately.
    xml.push_str(empty_wide);
    let over_docx = build_docx(&format!("{xml}</w:tr></w:tbl></w:body></w:document>"), &[]);
    assert_eq!(
        extract_document(&over_docx),
        Err(ExtractDocumentError::LimitsExceeded)
    );
}

#[test]
fn enforces_incremental_row_paragraph_and_nested_cell_budgets() {
    // 1. Empty <w:tr> flood (> 20,000 rows).
    let docx_empty_rows = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{}</w:tbl></w:body></w:document>"#,
        "<w:tr></w:tr>".repeat(20_001)
    );
    assert_eq!(
        extract_document(&build_docx(&docx_empty_rows, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );

    // 2. Empty <hp:tr> flood (> 20,000 rows) in HWPX.
    let hwpx_empty_rows = format!(
        r#"<?xml version="1.0"?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p><hp:run><hp:tbl>{}</hp:tbl></hp:run></hp:p></hs:sec>"#,
        "<hp:tr></hp:tr>".repeat(20_001)
    );
    assert_eq!(
        extract_document(&build_hwpx_with_parts(&[&hwpx_empty_rows], &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );

    // 3. In-cell paragraph count flood (> 20,000 non-empty <w:p> inside one <w:tc>).
    let cell_para_count = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl></w:body></w:document>"#,
        "<w:p><w:r><w:t>a</w:t></w:r></w:p>".repeat(20_001)
    );
    assert_eq!(
        extract_document(&build_docx(&cell_para_count, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );

    // 4. In-cell paragraph byte flood (~5 MiB across 100 paragraphs inside one <w:tc>,
    //    each under MAX_DOC_PARAGRAPH_BYTES so cumulative MAX_DOC_TEXT_BYTES triggers).
    let para_50k = format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "x".repeat(50_000));
    let cell_para_bytes = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl></w:body></w:document>"#,
        para_50k.repeat(100)
    );
    assert_eq!(
        extract_document(&build_docx(&cell_para_bytes, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );

    // 5. Nested table cell floods in DOCX and HWPX (> 20,000 cells at table_depth > 1).
    let docx_nested = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc><w:tbl><w:tr>{}</w:tr></w:tbl></w:tc></w:tr></w:tbl></w:body></w:document>"#,
        "<w:tc/>".repeat(20_001)
    );
    assert_eq!(
        extract_document(&build_docx(&docx_nested, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );
    let hwpx_nested = format!(
        r#"<?xml version="1.0"?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p><hp:run><hp:tbl><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:tbl><hp:tr>{}</hp:tr></hp:tbl></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#,
        "<hp:tc/>".repeat(20_001)
    );
    assert_eq!(
        extract_document(&build_hwpx_with_parts(&[&hwpx_nested], &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );
}

#[test]
fn rejects_xml_comment_and_skipped_element_decompression_bombs() {
    // 34 MiB inside an XML comment emits zero text into DocBuilder, directly exercising
    // StrictByteSource's MAX_UNPACKED_BYTES (32 MiB) cap.
    let mut comment_bomb = String::with_capacity(34 * 1024 * 1024 + 256);
    comment_bomb.push_str(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><!-- "#,
    );
    comment_bomb.push_str(&"a".repeat(34 * 1024 * 1024));
    comment_bomb.push_str(" --><w:body><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:body></w:document>");
    assert_eq!(
        extract_document(&build_docx(&comment_bomb, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );

    // 34 MiB inside a skipped <w:del> revision also emits zero text into DocBuilder.
    let mut del_bomb = String::with_capacity(34 * 1024 * 1024 + 256);
    del_bomb.push_str(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:del><w:r><w:delText>"#,
    );
    del_bomb.push_str(&"b".repeat(34 * 1024 * 1024));
    del_bomb
        .push_str("</w:delText></w:r></w:del><w:r><w:t>ok</w:t></w:r></w:p></w:body></w:document>");
    assert_eq!(
        extract_document(&build_docx(&del_bomb, &[])),
        Err(ExtractDocumentError::LimitsExceeded)
    );
}
