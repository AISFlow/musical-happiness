use super::fixtures::{
    DocPiece, DocProtection, DocTable, HwpTableHeader, build_cfb_v3, build_doc, build_docx,
    build_encrypted_docx_cfb, build_encrypted_hwpx, build_hwp, build_hwp_with_doc_info,
    build_hwpx_with_parts, build_zip, hwp_para_header, hwp_para_shape, hwp_para_text_at,
    hwp_record, hwp_table_records,
};
use super::{
    DocBlock, DocTableCell, DocTableData, DocTableRow, DocumentFormat, ExtractDocumentError,
    extract_document,
};

fn header_cell(colspan: u16, rowspan: u16, text: &str) -> DocTableCell {
    DocTableCell {
        header: true,
        colspan,
        rowspan,
        paragraphs: vec![text.to_owned()],
    }
}

fn body_cell(colspan: u16, rowspan: u16, text: &str) -> DocTableCell {
    DocTableCell {
        header: false,
        colspan,
        rowspan,
        paragraphs: vec![text.to_owned()],
    }
}

#[test]
fn docx_extracts_headings_paragraphs_tables_and_spans() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:pPr><w:outlineLvl w:val="0"/></w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="SubHead">
    <w:name w:val="Custom Sub"/>
    <w:basedOn w:val="Heading2"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
  </w:style>
</w:styles>"#;

    let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>연간 프로젝트 계획</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="SubHead"/></w:pPr>
      <w:r><w:t>일정 요약</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>첫 줄</w:t><w:br/><w:t>둘째 줄</w:t></w:r>
      <w:del><w:r><w:delText>삭제된 문구</w:delText></w:r></w:del>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:p><w:r><w:t>구분</w:t></w:r></w:p></w:tc>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>담당</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>개발</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>백엔드</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>김철수</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        <w:tc><w:p><w:r><w:t>프론트엔드</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>이영희</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

    let bytes = build_docx(doc, &[("word/styles.xml", styles)]);
    let extracted = extract_document(&bytes).expect("docx extracts cleanly");
    assert_eq!(extracted.format, DocumentFormat::Docx);
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Heading {
                level: 1,
                text: "연간 프로젝트 계획".to_owned(),
            },
            DocBlock::Heading {
                level: 2,
                text: "일정 요약".to_owned(),
            },
            DocBlock::Paragraph("첫 줄\n둘째 줄".to_owned()),
            DocBlock::Table(DocTableData {
                rows: vec![
                    DocTableRow {
                        cells: vec![header_cell(1, 1, "구분"), header_cell(2, 1, "담당")],
                    },
                    DocTableRow {
                        cells: vec![
                            body_cell(1, 2, "개발"),
                            body_cell(1, 1, "백엔드"),
                            body_cell(1, 1, "김철수"),
                        ],
                    },
                    DocTableRow {
                        cells: vec![body_cell(1, 1, "프론트엔드"), body_cell(1, 1, "이영희")],
                    },
                ],
            }),
        ]
    );
}

#[test]
fn hwpx_extracts_headings_paragraphs_tables_and_skips_headers() {
    let header_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:paraProperties>
      <hh:paraPr id="0"><hh:heading type="NONE" level="0"/></hh:paraPr>
      <hh:paraPr id="1"><hh:heading type="OUTLINE" level="0"/></hh:paraPr>
      <hh:paraPr id="2"><hh:heading type="OUTLINE" level="2"/></hh:paraPr>
    </hh:paraProperties>
    <hh:styles>
      <hh:style id="0" type="PARA" name="바탕글" engName="Normal" paraPrIDRef="0"/>
      <hh:style id="1" type="PARA" name="개요 1" engName="Outline 1" paraPrIDRef="1"/>
    </hh:styles>
  </hh:refList>
</hh:head>"#;

    let section0 = r#"<?xml version="1.0" encoding="UTF-8"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="1" styleIDRef="1"><hp:run><hp:t>분기 업무 보고</hp:t></hp:run></hp:p>
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run><hp:header><hp:subList><hp:p><hp:run><hp:t>머리글 무시</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:run>
    <hp:run><hp:t>본문 설명 &amp; 메모</hp:t></hp:run>
  </hp:p>
  <hp:p paraPrIDRef="2" styleIDRef="0"><hp:run><hp:t>세부 지표</hp:t></hp:run></hp:p>
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run>
      <hp:tbl rowCnt="2" colCnt="2">
        <hp:tr>
          <hp:tc header="1"><hp:subList><hp:p><hp:run><hp:t>항목</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/></hp:tc>
          <hp:tc header="1"><hp:subList><hp:p><hp:run><hp:t>결과</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/></hp:tc>
        </hp:tr>
        <hp:tr>
          <hp:tc header="0"><hp:subList><hp:p><hp:run><hp:t>가져오기</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="1"/><hp:cellSpan colSpan="1" rowSpan="1"/></hp:tc>
          <hp:tc header="0"><hp:subList><hp:p><hp:run><hp:t>완료</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="1"/><hp:cellSpan colSpan="1" rowSpan="1"/></hp:tc>
        </hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"#;

    let bytes = build_hwpx_with_parts(
        &[section0],
        &[("Contents/header.xml", header_xml.as_bytes())],
    );
    let extracted = extract_document(&bytes).expect("hwpx extracts cleanly");
    assert_eq!(extracted.format, DocumentFormat::Hwpx);
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Heading {
                level: 1,
                text: "분기 업무 보고".to_owned(),
            },
            DocBlock::Paragraph("본문 설명 & 메모".to_owned()),
            DocBlock::Heading {
                level: 3,
                text: "세부 지표".to_owned(),
            },
            DocBlock::Table(DocTableData {
                rows: vec![
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: true,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["항목".to_owned()],
                            },
                            DocTableCell {
                                header: true,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["결과".to_owned()],
                            },
                        ],
                    },
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["가져오기".to_owned()],
                            },
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["완료".to_owned()],
                            },
                        ],
                    },
                ],
            }),
        ]
    );
}

#[test]
fn hwp_extracts_outline_headings_paragraphs_and_tables_with_spans() {
    let mut doc_info = Vec::new();
    doc_info.extend_from_slice(&hwp_para_shape(None)); // id 0: normal
    doc_info.extend_from_slice(&hwp_para_shape(Some(0))); // id 1: H1
    doc_info.extend_from_slice(&hwp_para_shape(Some(1))); // id 2: H2

    let mut section = Vec::new();
    section.extend_from_slice(&hwp_para_header(0, 1, 0));
    section.extend_from_slice(&hwp_para_text_at(1, "한글 문서 제목"));

    section.extend_from_slice(&hwp_para_header(0, 0, 0));
    section.extend_from_slice(&hwp_para_text_at(1, "도입 문단입니다."));

    // Repeating page header should be skipped cleanly.
    section.extend_from_slice(&hwp_record(71, 1, b"daeh"));
    section.extend_from_slice(&hwp_para_header(2, 0, 0));
    section.extend_from_slice(&hwp_para_text_at(3, "반복 머리말"));

    section.extend_from_slice(&hwp_para_header(0, 2, 0));
    section.extend_from_slice(&hwp_para_text_at(1, "예산 표"));

    // Cells supplied out of row-major order to verify sorting by (row, col).
    let cells: &[(u16, u16, u16, u16, &[&str])] = &[
        (1, 0, 1, 1, &["서버"]),
        (0, 1, 1, 1, &["금액"]),
        (0, 0, 1, 1, &["내역"]),
        (1, 1, 1, 1, &["100만원"]),
    ];
    section.extend_from_slice(&hwp_table_records(
        1,
        HwpTableHeader::RepeatFirstRow,
        2,
        2,
        cells,
    ));

    let bytes = build_hwp_with_doc_info(1, Some(&doc_info), &[&section]);
    let extracted = extract_document(&bytes).expect("hwp extracts cleanly");
    assert_eq!(extracted.format, DocumentFormat::Hwp);
    assert_eq!(
        extracted.blocks,
        vec![
            DocBlock::Heading {
                level: 1,
                text: "한글 문서 제목".to_owned(),
            },
            DocBlock::Paragraph("도입 문단입니다.".to_owned()),
            DocBlock::Heading {
                level: 2,
                text: "예산 표".to_owned(),
            },
            DocBlock::Table(DocTableData {
                rows: vec![
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: true,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["내역".to_owned()],
                            },
                            DocTableCell {
                                header: true,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["금액".to_owned()],
                            },
                        ],
                    },
                    DocTableRow {
                        cells: vec![
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["서버".to_owned()],
                            },
                            DocTableCell {
                                header: false,
                                colspan: 1,
                                rowspan: 1,
                                paragraphs: vec!["100만원".to_owned()],
                            },
                        ],
                    },
                ],
            }),
        ]
    );
}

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
