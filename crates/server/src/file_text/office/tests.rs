use super::super::cfb::read_u32_le;
use super::super::fixtures::{
    DocPiece, DocProtection, DocTable, build_doc, build_docx, build_hwp, build_simple_docx,
    build_simple_hwp, build_simple_hwpx, build_zip, hwp_para_text,
};
use super::{
    MAX_OFFICE_TEXT_BYTES, MAX_PART_RATIO, OfficeFormat, OfficeText, extract_office_text,
    sniff_office_format,
};
use crate::file_text::ExtractedText;

fn text_of(bytes: &[u8]) -> ExtractedText {
    let format = sniff_office_format(bytes).expect("an office document");
    match extract_office_text(bytes, format) {
        OfficeText::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

const WORD_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

#[test]
fn the_format_is_told_by_the_bytes_whatever_the_name_says() {
    let docx = build_simple_docx(&["word"]);
    let hwpx = build_simple_hwpx(&["한글"]);
    let hwp = build_simple_hwp(&["한글"]);
    assert_eq!(sniff_office_format(&docx), Some(OfficeFormat::Docx));
    assert_eq!(sniff_office_format(&hwpx), Some(OfficeFormat::Hwpx));
    assert_eq!(sniff_office_format(&hwp), Some(OfficeFormat::Hwp));
    assert!(OfficeFormat::Hwp.is_hangul() && OfficeFormat::Hwpx.is_hangul());
    assert!(!OfficeFormat::Docx.is_hangul());

    let word97 = build_doc(
        &[DocPiece::Utf16("word 97")],
        DocTable::Table0,
        DocProtection::Plain,
    );
    for other in [
        word97.as_slice(),
        b"%PDF-1.7\n".as_slice(),
        b"PK\x03\x04 not a zip at all".as_slice(),
        build_zip(&[("readme.txt", b"plain")]).as_slice(),
        b"".as_slice(),
    ] {
        assert_eq!(
            sniff_office_format(other),
            None,
            "{:?}",
            &other[..other.len().min(8)]
        );
    }
}

#[test]
fn hangul_utf16le_comes_out_as_nfc_utf8() {
    // 한국어 decomposed into conjoining jamo (NFD), as a Mac writes it.
    let decomposed = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}\u{110B}\u{1165}";
    let hwp = build_simple_hwp(&[decomposed, "논문 요약"]);
    let text = text_of(&hwp);
    assert_eq!(text.text, "한국어\n논문 요약");
    assert!(!text.truncated);

    let hwpx = build_simple_hwpx(&["주의 집중", decomposed]);
    assert_eq!(text_of(&hwpx).text, "주의 집중\n한국어");
    let docx = build_simple_docx(&["Attention", decomposed]);
    assert_eq!(text_of(&docx).text, "Attention\n한국어");
}

#[test]
fn a_locked_hwp_has_no_text_to_read() {
    for flags in [0b10_u32, 0b100, 0b1_0000, 1 << 8, 1 << 10] {
        let locked = build_hwp(flags | 1, &[&hwp_para_text("비밀")]);
        assert_eq!(sniff_office_format(&locked), Some(OfficeFormat::Hwp));
        assert_eq!(
            extract_office_text(&locked, OfficeFormat::Hwp),
            OfficeText::Locked,
            "flags {flags:#x}"
        );
    }
}

#[test]
fn a_part_that_unpacks_past_the_ratio_is_refused_before_it_is_unpacked() {
    let mut xml = format!("<w:document {WORD_NS}><w:body>");
    while xml.len() < 8 * 1024 * 1024 {
        xml.push_str("<w:r/>");
    }
    xml.push_str("<w:p><w:r><w:t>tail</w:t></w:r></w:p></w:body></w:document>");
    let bomb = build_docx(&xml, &[]);
    assert!(
        u64::try_from(xml.len()).expect("fits")
            > u64::try_from(bomb.len()).expect("fits") * MAX_PART_RATIO,
        "the fixture packs past the ratio"
    );
    assert_eq!(sniff_office_format(&bomb), Some(OfficeFormat::Docx));
    assert_eq!(
        extract_office_text(&bomb, OfficeFormat::Docx),
        OfficeText::TooLarge
    );
}

#[test]
fn an_archive_of_too_many_entries_is_neither_sniffed_nor_read() {
    let names: Vec<String> = (0..4_100).map(|i| format!("media/{i}.bin")).collect();
    let document = format!("<w:document {WORD_NS}><w:body/></w:document>");
    let mut entries: Vec<(&str, &[u8])> = vec![("word/document.xml", document.as_bytes())];
    entries.extend(names.iter().map(|name| (name.as_str(), b"x".as_slice())));
    let crowded = build_zip(&entries);
    assert_eq!(sniff_office_format(&crowded), None);
    assert_eq!(
        extract_office_text(&crowded, OfficeFormat::Docx),
        OfficeText::TooLarge
    );
}

#[test]
fn a_document_type_and_its_entities_are_never_expanded() {
    let lol = "lol".repeat(10);
    let xml = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE w:document [<!ENTITY a \"{lol}\">\
         <!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;\"><!ENTITY c \"&b;&b;&b;&b;&b;&b;\">\
         <!ENTITY ext SYSTEM \"file:///etc/passwd\">]>\
         <w:document {WORD_NS}><w:body><w:p><w:r><w:t>before &c; &ext; after &amp; &#xD55C;</w:t>\
         </w:r></w:p></w:body></w:document>"
    );
    let text = text_of(&build_docx(&xml, &[])).text;
    assert!(
        !text.contains("lollol"),
        "entities stay unexpanded: {text:?}"
    );
    assert!(
        !text.contains("root:"),
        "no external entity is fetched: {text:?}"
    );
    assert!(
        text.contains("before") && text.contains("after & 한"),
        "{text:?}"
    );
}

#[test]
fn nesting_a_hundred_thousand_deep_is_read_without_recursion() {
    let depth = 100_000;
    let mut xml = format!("<w:document {WORD_NS}><w:body>");
    xml.push_str(&"<w:sdt><w:sdtContent>".repeat(depth));
    xml.push_str("<w:p><w:r><w:t>deep</w:t></w:r></w:p>");
    xml.push_str(&"</w:sdtContent></w:sdt>".repeat(depth));
    xml.push_str("</w:body></w:document>");
    let docx = build_docx(&xml, &[]);
    // A small stack: an extractor that recursed per element would overflow it.
    let text = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || text_of(&docx).text)
        .expect("thread starts")
        .join()
        .expect("no stack overflow");
    assert_eq!(text, "deep");
}

#[test]
fn a_compound_file_whose_chain_loops_gives_no_text_and_no_panic() {
    let mut hwp = build_simple_hwp(&["순환"]);
    let fat_sector = read_u32_le(&hwp, 76).expect("first FAT sector");
    let fat_offset = (usize::try_from(fat_sector).expect("sector") + 1) * 512;
    hwp[fat_offset..fat_offset + 4].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(sniff_office_format(&hwp), None);
    assert_eq!(
        extract_office_text(&hwp, OfficeFormat::Hwp),
        OfficeText::Text(ExtractedText::EMPTY)
    );
}

#[test]
fn the_text_kept_stops_at_the_office_bound_on_a_character() {
    let paragraph = "가나다라마바사 ".repeat(1_000);
    let paragraphs: Vec<&str> = std::iter::repeat_n(paragraph.as_str(), 60).collect();
    let text = text_of(&build_simple_docx(&paragraphs));
    assert!(text.truncated);
    assert!(text.text.len() <= MAX_OFFICE_TEXT_BYTES);
    assert!(text.text.len() > MAX_OFFICE_TEXT_BYTES - 64);
}

#[test]
fn bytes_past_the_input_bound_are_not_read() {
    let mut huge = build_simple_docx(&["small"]);
    huge.resize(super::MAX_EXTRACT_INPUT_BYTES + 1, 0);
    assert_eq!(
        extract_office_text(&huge, OfficeFormat::Docx),
        OfficeText::TooLarge
    );
}
