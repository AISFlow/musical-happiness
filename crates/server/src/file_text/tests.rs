use std::io::Write as _;
use std::time::Instant;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::cfb::read_u32_le;
use super::fixtures::{
    DocPiece, DocProtection, DocTable, build_cfb_v3, build_doc, build_docx, build_hwp, build_hwpx,
    build_simple_docx, build_zip, hwp_para_text, hwp_para_text_units, hwp_record,
};
use super::{MAX_EXTRACTED_BYTES, extract_file_text, may_have_extractable_text};

#[test]
fn docx_extracts_body_tables_headers_footers_and_notes() {
    let document = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:body>
        <w:p><w:r><w:t>계약서 &amp; 약관</w:t><w:tab/><w:t>제1조</w:t><w:br/><w:t>둘째 줄</w:t></w:r></w:p>
        <w:tbl><w:tr>
          <w:tc><w:p><w:r><w:t>항목</w:t></w:r></w:p></w:tc>
          <w:tc><w:p><w:r><w:t>금액 100만원</w:t></w:r></w:p></w:tc>
        </w:tr></w:tbl>
      </w:body>
    </w:document>"#;
    let header = r"<w:hdr><w:p><w:r><w:t>머리글 기밀문서</w:t></w:r></w:p></w:hdr>";
    let footer = r"<w:ftr><w:p><w:r><w:t>바닥글 1쪽</w:t></w:r></w:p></w:ftr>";
    let footnotes = r"<w:footnotes><w:footnote><w:p><w:r><w:t>각주 참고사항</w:t></w:r></w:p></w:footnote></w:footnotes>";
    let endnotes = r"<w:endnotes><w:endnote><w:p><w:r><w:t>미주 출처</w:t></w:r></w:p></w:endnote></w:endnotes>";

    let bytes = build_docx(
        document,
        &[
            ("word/header1.xml", header),
            ("word/footer1.xml", footer),
            ("word/footnotes.xml", footnotes),
            ("word/endnotes.xml", endnotes),
        ],
    );
    assert!(may_have_extractable_text(&bytes), "ZIP magic recognized");
    let text = extract_file_text(&bytes);
    assert_eq!(
        text,
        "계약서 & 약관 제1조\n둘째 줄\n항목\n금액 100만원\n머리글 기밀문서\n바닥글 1쪽\n각주 참고사항\n미주 출처"
    );
}

#[test]
fn hwpx_extracts_multiple_sections_tables_and_spaces_in_numeric_order() {
    let sec0 = r"<hs:sec><hp:p><hp:run><hp:t>첫째 섹션<hp:fwSpace/>공백<hp:nbSpace/>묶음<hp:tab/>탭<hp:lineBreak/>개행</hp:t></hp:run></hp:p></hs:sec>";
    let sec1 = r"<hs:sec><hp:tbl><hp:tr><hp:tc><hp:p><hp:run><hp:t>표셀A</hp:t></hp:run></hp:p></hp:tc><hp:tc><hp:p><hp:run><hp:t>표셀B</hp:t></hp:run></hp:p></hp:tc></hp:tr></hp:tbl></hs:sec>";
    let sec2 = r"<hs:sec><hp:p><hp:run><hp:t>셋째 섹션 <![CDATA[특수<기호>]]></hp:t></hp:run></hp:p></hs:sec>";

    let bytes = build_hwpx(&[sec0, sec1, sec2]);
    let text = extract_file_text(&bytes);
    assert_eq!(
        text,
        "첫째 섹션 공백 묶음 탭\n개행\n표셀A\n표셀B\n셋째 섹션 특수<기호>"
    );
}

#[test]
fn hwpx_is_detected_by_mimetype_even_without_manifest() {
    let sec0 =
        r"<hs:sec><hp:p><hp:run><hp:t>매니페스트 없는 한글문서</hp:t></hp:run></hp:p></hs:sec>";
    let bytes = build_zip(&[
        ("mimetype", b"application/hwp+zip"),
        ("Contents/section0.xml", sec0.as_bytes()),
    ]);
    assert_eq!(extract_file_text(&bytes), "매니페스트 없는 한글문서");
}

#[test]
fn hwp_extracts_compressed_and_uncompressed_with_control_codes_and_surrogates() {
    // Extended control code 11 (drawing/table anchor: 8 u16s) + inline tab + emoji surrogate pair.
    let mut units: Vec<u16> = Vec::new();
    units.extend("한글".encode_utf16());
    // 8-u16 extended control (code 11 + 6 bogus payload u16s that must NOT leak as text + 11)
    units.extend([11, 0xAC00, 0xAC01, 0xAC02, 0xAC03, 0xAC04, 0xAC05, 11]);
    // 8-u16 inline tab control (code 9 + 6 payload u16s + 9)
    units.extend([9, 0x1234, 0x5678, 0, 0, 0, 0, 9]);
    units.extend("본문".encode_utf16());
    // Single-u16 char control 0 and 24 (must be skipped cleanly)
    units.push(0);
    units.push(24);
    // Single-u16 line break (10)
    units.push(10);
    // Emoji (surrogate pair U+1F600) + Korean
    units.extend("😀완료".encode_utf16());
    units.push(13);

    let mut sec0 = Vec::new();
    // Non-text record (tag 66) must be skipped cleanly.
    sec0.extend_from_slice(&hwp_record(66, 0, &[0xAA; 24]));
    sec0.extend_from_slice(&hwp_para_text_units(&units));
    let sec1 = hwp_para_text("두 번째 구역");

    let compressed = build_hwp(1, &[&sec0, &sec1]);
    let uncompressed = build_hwp(0, &[&sec0, &sec1]);

    assert!(
        may_have_extractable_text(&compressed),
        "CFB magic recognized"
    );
    assert_eq!(
        extract_file_text(&compressed),
        "한글 본문\n😀완료\n두 번째 구역"
    );
    assert_eq!(
        extract_file_text(&uncompressed),
        "한글 본문\n😀완료\n두 번째 구역"
    );
}

#[test]
fn doc_extracts_mixed_utf16_korean_and_cp1252_english_pieces_and_skips_field_codes() {
    // Field code \x13 HYPERLINK "https://hidden" \x14 Visible \x15 + CP1252 smart quotes/euro.
    let cp1252_piece: Vec<u8> =
        b"Hello\tWorld\r\x80100 \x93Quoted\x94\x13HYPERLINK secret\x14Shown\x15\r".to_vec();
    let utf16_piece = "한국어 구형 워드 문서\x07표셀 다음줄\r";

    for table in [DocTable::Table0, DocTable::Table1] {
        let bytes = build_doc(
            &[
                DocPiece::Cp1252(&cp1252_piece),
                DocPiece::Utf16(utf16_piece),
            ],
            table,
            DocProtection::Plain,
        );
        let text = extract_file_text(&bytes);
        assert!(
            !text.contains("HYPERLINK") && !text.contains("secret"),
            "field instructions must not leak: {text:?}"
        );
        assert_eq!(
            text, "Hello World\n€100 “Quoted”Shown\n한국어 구형 워드 문서\n표셀 다음줄",
            "table={table:?}"
        );
    }
}

#[test]
fn encrypted_and_distributed_documents_fail_open_to_empty() {
    let sec = hwp_para_text("비밀 내용");
    let encrypted_hwp = build_hwp(1 | (1 << 1), &[&sec]);
    let distributed_hwp = build_hwp(1 | (1 << 2), &[&sec]);
    let encrypted_doc = build_doc(
        &[DocPiece::Utf16("비밀 워드")],
        DocTable::Table0,
        DocProtection::Encrypted,
    );

    assert_eq!(extract_file_text(&encrypted_hwp), "");
    assert_eq!(extract_file_text(&distributed_hwp), "");
    assert_eq!(extract_file_text(&encrypted_doc), "");
}

#[test]
fn corrupt_truncated_and_unknown_bytes_never_panic_and_return_empty() {
    let valid_docx = build_simple_docx(&["정상 문단"]);
    let valid_hwp = build_hwp(1, &[&hwp_para_text("정상 한글")]);
    let valid_doc = build_doc(
        &[DocPiece::Utf16("정상 워드")],
        DocTable::Table0,
        DocProtection::Plain,
    );

    for sample in [
        &b""[..],
        &b"plain text file"[..],
        &b"%PDF-1.7\nhello"[..],
        &b"\x89PNG\r\n\x1a\n"[..],
        &b"PK\x03\x04corrupt"[..],
        &valid_docx[..valid_docx.len() / 2],
        &valid_hwp[..64],
        &valid_hwp[..valid_hwp.len() / 2],
        &valid_doc[..200],
        &valid_doc[..valid_doc.len() / 2],
    ] {
        let extracted = extract_file_text(sample);
        assert!(
            extracted.is_empty(),
            "corrupt/truncated/unknown input len={} should yield empty, got {extracted:?}",
            sample.len()
        );
    }
}

#[test]
fn zip_bomb_and_excessive_entries_stop_fast_within_bounds() {
    // 1. Archive with > 4,096 entries is refused immediately.
    let many_names: Vec<String> = (0..4_100).map(|i| format!("entry_{i}.txt")).collect();
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(many_names.len() + 1);
    entries.push((
        "word/document.xml",
        b"<w:document><w:body><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:body></w:document>",
    ));
    for name in &many_names {
        entries.push((name.as_str(), b"x"));
    }
    let too_many = build_zip(&entries);
    assert_eq!(extract_file_text(&too_many), "");

    // 2. Deflate bomb inside word/document.xml: 40 MiB of empty XML tags compresses to ~40 KiB.
    let mut huge_xml = String::from("<w:document><w:body>");
    let chunk = "<w:r/>";
    while huge_xml.len() < 40 * 1024 * 1024 {
        huge_xml.push_str(chunk);
    }
    huge_xml
        .push_str("<w:p><w:r><w:t>도달하면 안되는 끝부분</w:t></w:r></w:p></w:body></w:document>");
    let bomb = build_docx(&huge_xml, &[]);

    let started = Instant::now();
    let extracted = extract_file_text(&bomb);
    let elapsed = started.elapsed();
    assert_eq!(
        extracted, "",
        "32 MiB budget halts before end of 40 MiB bomb"
    );
    assert!(
        elapsed.as_secs() < 5,
        "zip bomb extraction took too long: {elapsed:?}"
    );
}

#[test]
fn hwp_deflate_bomb_stops_fast_without_oom() {
    // 40 MiB of zeroes compressed via raw DEFLATE into BodyText/Section0.
    let zeros = vec![0_u8; 40 * 1024 * 1024];
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&zeros).expect("deflate bomb encodes");
    let compressed_bomb = encoder.finish().expect("deflate bomb finishes");

    let mut file_header = vec![0_u8; 256];
    file_header[..17].copy_from_slice(b"HWP Document File");
    file_header[36..40].copy_from_slice(&1_u32.to_le_bytes());

    let hwp_bomb = build_cfb_v3(
        &[("FileHeader", file_header.as_slice())],
        Some(("BodyText", &[("Section0", compressed_bomb.as_slice())])),
    );
    let started = Instant::now();
    let extracted = extract_file_text(&hwp_bomb);
    assert_eq!(extracted, "");
    assert!(
        started.elapsed().as_secs() < 5,
        "hwp deflate bomb must terminate quickly"
    );
}

#[test]
fn cyclic_fat_in_cfb_fails_open_to_empty() {
    let mut hwp = build_hwp(0, &[&hwp_para_text("순환 테스트")]);
    // Corrupt the FAT sector so sector 0 points back to sector 0 (direct cycle).
    let fat_sector = read_u32_le(&hwp, 76).expect("first fat sector");
    let fat_offset = (usize::try_from(fat_sector).expect("sector") + 1) * 512;
    hwp[fat_offset..fat_offset + 4].copy_from_slice(&0_u32.to_le_bytes());

    assert_eq!(extract_file_text(&hwp), "");
}

#[test]
fn extracted_output_truncates_at_128_kib_on_utf8_char_boundary() {
    // Each Hangul character is 3 bytes in UTF-8; 60_000 chars = 180_000 bytes > 128 KiB.
    let huge_korean = "가".repeat(60_000);
    let docx = build_simple_docx(&[&huge_korean]);
    let text = extract_file_text(&docx);
    assert!(
        text.len() <= MAX_EXTRACTED_BYTES,
        "length {} exceeded {MAX_EXTRACTED_BYTES}",
        text.len()
    );
    // 128 KiB = 131_072 bytes; largest multiple of 3 <= 131_072 is 131_070 bytes (43_690 chars).
    assert_eq!(text.len(), (MAX_EXTRACTED_BYTES / 3) * 3);
    assert!(text.chars().all(|c| c == '가'), "clean UTF-8 boundary cut");
}
