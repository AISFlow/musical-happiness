//! HWP trailing rowspan / plain-stream budget and HWPX nested table reading-order tests.

use crate::file_text::cfb::Cfb;
use crate::file_text::fixtures::{
    HwpTableHeader, build_hwp_with_doc_info, build_hwpx_with_parts, hwp_para_header,
    hwp_para_text_at, hwp_record, hwp_table_records,
};
use crate::file_text::hwp_structured::extract_hwp_document;
use crate::file_text::{DocBlock, DocTableCell, ExtractDocumentError, extract_document};

#[test]
fn hwp_preserves_trailing_rowspan_rows_and_accurate_plain_stream_budget() {
    // 1. 3-row HWP table where row 2 is fully covered by vertical merges from rows 0 and 1.
    let mut section = Vec::new();
    let cells: &[(u16, u16, u16, u16, &[&str])] = &[
        (0, 0, 1, 3, &["병합"]),
        (0, 1, 1, 1, &["1행"]),
        (1, 1, 1, 2, &["2-3행"]),
    ];
    section.extend_from_slice(&hwp_table_records(1, HwpTableHeader::Plain, 3, 2, cells));
    let hwp = build_hwp_with_doc_info(1, None, &[&section]);
    let extracted = extract_document(&hwp).expect("hwp trailing rowspan extracts");
    let [DocBlock::Table(table)] = extracted.blocks.as_slice() else {
        panic!("expected table, got {:?}", extracted.blocks);
    };
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[0].cells[0].rowspan, 3);
    assert_eq!(table.rows[1].cells[0].rowspan, 2);
    assert_eq!(table.rows[2].cells, Vec::<DocTableCell>::new());

    // 2. Uncompressed HWP (flags = 0, StreamCompression::Plain) totaling ~120 KiB across
    //    DocInfo + Section0 must NOT be double-charged against a 180 KiB budget
    //    (double charging would consume ~240 KiB and fail with LimitsExceeded).
    let dummy_payload = vec![0_u8; 40_000];
    let dummy_record = hwp_record(99, 0, &dummy_payload);
    let mut big_doc_info = Vec::with_capacity(dummy_record.len() * 3);
    for _ in 0..3 {
        big_doc_info.extend_from_slice(&dummy_record);
    }
    let mut plain_section = Vec::new();
    plain_section.extend_from_slice(&hwp_para_header(0, 0, 0));
    plain_section.extend_from_slice(&hwp_para_text_at(1, "비압축 본문"));
    let plain_hwp = build_hwp_with_doc_info(0, Some(&big_doc_info), &[&plain_section]);
    let cfb = Cfb::parse(&plain_hwp).expect("valid CFB");
    let mut tight_budget = 180 * 1024_u64;
    let plain_extracted = extract_hwp_document(&cfb, &mut tight_budget)
        .expect("recognized as HWP")
        .expect("120 KiB plain HWP must not be double-charged against 180 KiB budget");
    assert_eq!(
        plain_extracted.blocks,
        vec![DocBlock::Paragraph("비압축 본문".to_owned())]
    );

    // 3. Cfb::read_stream_strict surfaces LimitsExceeded instead of silently returning empty.
    let mut tiny_budget = 512_u64;
    let limited = extract_hwp_document(&cfb, &mut tiny_budget);
    assert_eq!(limited, Some(Err(ExtractDocumentError::LimitsExceeded)));
}

#[test]
fn hwpx_preserves_reading_order_around_inline_nested_table() {
    let section0 = r#"<?xml version="1.0" encoding="UTF-8"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p>
    <hp:run>
      <hp:tbl rowCnt="1" colCnt="1">
        <hp:tr>
          <hp:tc header="0">
            <hp:subList>
              <hp:p>
                <hp:run><hp:t>Before</hp:t></hp:run>
                <hp:run>
                  <hp:tbl rowCnt="1" colCnt="2">
                    <hp:tr>
                      <hp:tc><hp:subList><hp:p><hp:run><hp:t>N1</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                      <hp:tc><hp:subList><hp:p><hp:run><hp:t>N2</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                    </hp:tr>
                  </hp:tbl>
                </hp:run>
                <hp:run><hp:t>After</hp:t></hp:run>
              </hp:p>
            </hp:subList>
            <hp:cellAddr colAddr="0" rowAddr="0"/>
            <hp:cellSpan colSpan="1" rowSpan="1"/>
          </hp:tc>
        </hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"#;
    let bytes = build_hwpx_with_parts(&[section0], &[]);
    let extracted = extract_document(&bytes).expect("inline nested table extracts cleanly");
    let [DocBlock::Table(table)] = extracted.blocks.as_slice() else {
        panic!("expected table, got {:?}", extracted.blocks);
    };
    assert_eq!(
        table.rows[0].cells[0].paragraphs,
        vec![
            "Before".to_owned(),
            "N1 | N2".to_owned(),
            "After".to_owned()
        ]
    );
}

#[test]
fn hwpx_flattens_triple_nested_table_into_parent_cell_in_reading_order() {
    let section0 = r#"<?xml version="1.0" encoding="UTF-8"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p>
    <hp:run>
      <hp:tbl rowCnt="1" colCnt="1">
        <hp:tr>
          <hp:tc header="0">
            <hp:subList>
              <hp:p><hp:run><hp:t>OuterBefore</hp:t></hp:run></hp:p>
              <hp:p>
                <hp:run>
                  <hp:tbl rowCnt="1" colCnt="2">
                    <hp:tr>
                      <hp:tc>
                        <hp:subList>
                          <hp:p>
                            <hp:run><hp:t>Before</hp:t></hp:run>
                            <hp:run>
                              <hp:tbl rowCnt="2" colCnt="2">
                                <hp:tr>
                                  <hp:tc><hp:subList><hp:p><hp:run><hp:t>I1</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                                  <hp:tc><hp:subList><hp:p><hp:run><hp:t>I2</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                                </hp:tr>
                                <hp:tr>
                                  <hp:tc><hp:subList><hp:p><hp:run><hp:t>I3</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                                  <hp:tc><hp:subList><hp:p><hp:run><hp:t>I4</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                                </hp:tr>
                              </hp:tbl>
                            </hp:run>
                            <hp:run><hp:t>After</hp:t></hp:run>
                          </hp:p>
                        </hp:subList>
                      </hp:tc>
                      <hp:tc><hp:subList><hp:p><hp:run><hp:t>MidRight</hp:t></hp:run></hp:p></hp:subList></hp:tc>
                    </hp:tr>
                  </hp:tbl>
                </hp:run>
              </hp:p>
              <hp:p><hp:run><hp:t>OuterAfter</hp:t></hp:run></hp:p>
            </hp:subList>
            <hp:cellAddr colAddr="0" rowAddr="0"/>
            <hp:cellSpan colSpan="1" rowSpan="1"/>
          </hp:tc>
        </hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"#;
    let bytes = build_hwpx_with_parts(&[section0], &[]);
    let extracted = extract_document(&bytes).expect("triple nested hwpx table extracts cleanly");
    let [DocBlock::Table(table)] = extracted.blocks.as_slice() else {
        panic!("expected single table block, got {:?}", extracted.blocks);
    };
    assert_eq!(
        table.rows[0].cells[0].paragraphs,
        vec![
            "OuterBefore".to_owned(),
            "Before I1 | I2 I3 | I4 After | MidRight".to_owned(),
            "OuterAfter".to_owned(),
        ],
        "3-level nested HWPX table must flatten into immediate parent cell in reading order"
    );
}

#[test]
fn hwpx_allows_multiple_large_nested_rows_within_parent_cell() {
    let chunk_a = "A".repeat(150 * 1024);
    let chunk_b = "B".repeat(150 * 1024);
    let section0 = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section"
        xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1">
    <hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1">
      <hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:tbl rowCnt="2" colCnt="1">
        <hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>{chunk_a}</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr>
        <hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>{chunk_b}</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr>
      </hp:tbl></hp:run></hp:p></hp:subList></hp:tc></hp:tr>
    </hp:tbl></hp:run></hp:p></hp:subList></hp:tc></hp:tr>
  </hp:tbl></hp:run></hp:p>
</hs:sec>"#
    );
    let extracted = extract_document(&build_hwpx_with_parts(&[&section0], &[]))
        .expect("two 150 KiB nested rows inside one parent cell must succeed");
    let [DocBlock::Table(table)] = extracted.blocks.as_slice() else {
        panic!("expected table block, got {:?}", extracted.blocks);
    };
    assert_eq!(
        table.rows[0].cells[0].paragraphs[0].len(),
        chunk_a.len() + 1 + chunk_b.len(),
        "combined 300 KiB parent cell must not fail single-paragraph MAX_DOC_PARAGRAPH_BYTES"
    );
}
