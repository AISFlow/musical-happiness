use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::super::cfb::read_u32_le;
use super::super::fixtures::{
    DocPiece, DocProtection, DocTable, build_doc, build_docx, build_encrypted_docx_cfb, build_hwp,
    build_simple_docx, build_simple_hwp, build_simple_hwpx, build_zip, hwp_para_text,
};
use super::{
    MAX_OFFICE_TEXT_BYTES, MAX_PART_RATIO, OfficeFormat, OfficeSniff, OfficeText,
    extract_office_text, sniff_office_format,
};
use crate::file_text::{ExtractedText, MAX_EXTRACT_INPUT_BYTES};

/// The text of `bytes` and `format`, read to the end.
fn read(bytes: &[u8], format: OfficeFormat) -> OfficeText {
    extract_office_text(bytes, format, Arc::default())
}

fn text_of(bytes: &[u8]) -> ExtractedText {
    let OfficeSniff::Office(format) = sniff_office_format(bytes) else {
        panic!("not an office document");
    };
    match read(bytes, format) {
        OfficeText::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

const WORD_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

#[test]
fn a_word_document_that_names_its_namespace_otherwise_than_w_is_read() {
    let ns = WORD_NS.replace("xmlns:w=", "xmlns:ns0=");
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ns0:document {ns}><ns0:body><ns0:p>\
         <ns0:r><ns0:t>Written by ElementTree</ns0:t></ns0:r></ns0:p></ns0:body></ns0:document>"
    );
    let text = text_of(&build_docx(&body, &[]));
    assert!(text.text.contains("Written by ElementTree"), "{text:?}");
    // Nor is a `t` of another namespace read as the document's.
    let other = format!(
        "<?xml version=\"1.0\"?><ns0:document {ns}><ns0:body><ns0:p><ns0:r>\
         <ns0:t>kept</ns0:t><w:t>not Word here</w:t></ns0:r></ns0:p></ns0:body></ns0:document>"
    );
    let text = text_of(&build_docx(&other, &[]));
    assert!(
        text.text.contains("kept") && !text.text.contains("not Word"),
        "{text:?}"
    );
}

/// An element is Word's by the namespace its prefix names where it stands: under a
/// second prefix of the namespace, or none, it is read; under a prefix bound to another
/// namespace below, it is not.
#[test]
fn a_word_element_is_told_by_its_namespace_not_by_its_prefix() {
    let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let both = format!(
        "<?xml version=\"1.0\"?><ns0:document xmlns:ns0=\"{uri}\" xmlns:w=\"{uri}\">\
         <ns0:body><w:p><w:r><w:t>Under w as well</w:t></w:r></w:p></ns0:body></ns0:document>"
    );
    let text = text_of(&build_docx(&both, &[]));
    assert!(text.text.contains("Under w as well"), "{text:?}");
    let unprefixed = format!(
        "<?xml version=\"1.0\"?><document xmlns=\"{uri}\"><body><p><r><t>No prefix</t>\
         </r></p></body></document>"
    );
    let text = text_of(&build_docx(&unprefixed, &[]));
    assert!(text.text.contains("No prefix"), "{text:?}");
    let rebound = format!(
        "<?xml version=\"1.0\"?><w:document xmlns:w=\"{uri}\"><w:body><w:p><w:r>\
         <w:t>Word's own</w:t></w:r></w:p><w:x xmlns:w=\"urn:example:other\"><w:t>Another's\
         </w:t></w:x><w:p><w:r><w:t>Word's again</w:t></w:r></w:p></w:body></w:document>"
    );
    let text = text_of(&build_docx(&rebound, &[]));
    assert!(
        text.text.contains("Word's own")
            && text.text.contains("Word's again")
            && !text.text.contains("Another's"),
        "{text:?}"
    );
}

#[test]
fn the_format_is_told_by_the_bytes_whatever_the_name_says() {
    let docx = build_simple_docx(&["word"]);
    let hwpx = build_simple_hwpx(&["한글"]);
    let hwp = build_simple_hwp(&["한글"]);
    assert_eq!(
        sniff_office_format(&docx),
        OfficeSniff::Office(OfficeFormat::Docx)
    );
    assert_eq!(
        sniff_office_format(&hwpx),
        OfficeSniff::Office(OfficeFormat::Hwpx)
    );
    assert_eq!(
        sniff_office_format(&hwp),
        OfficeSniff::Office(OfficeFormat::Hwp)
    );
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
            OfficeSniff::Other,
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
        assert_eq!(
            sniff_office_format(&locked),
            OfficeSniff::Office(OfficeFormat::Hwp)
        );
        assert_eq!(
            read(&locked, OfficeFormat::Hwp),
            OfficeText::Locked,
            "flags {flags:#x}"
        );
    }
}

#[test]
fn a_word_document_locked_with_a_password_is_told_locked() {
    assert_eq!(
        sniff_office_format(&build_encrypted_docx_cfb()),
        OfficeSniff::Locked
    );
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
    assert_eq!(
        sniff_office_format(&bomb),
        OfficeSniff::Office(OfficeFormat::Docx)
    );
    assert_eq!(read(&bomb, OfficeFormat::Docx), OfficeText::TooLarge);
}

#[test]
fn an_archive_of_too_many_entries_is_told_too_large_and_never_read() {
    let names: Vec<String> = (0..4_100).map(|i| format!("media/{i}.bin")).collect();
    let document = format!("<w:document {WORD_NS}><w:body/></w:document>");
    let mut entries: Vec<(&str, &[u8])> = vec![("word/document.xml", document.as_bytes())];
    entries.extend(names.iter().map(|name| (name.as_str(), b"x".as_slice())));
    let crowded = build_zip(&entries);
    assert_eq!(sniff_office_format(&crowded), OfficeSniff::TooLarge);
    assert_eq!(read(&crowded, OfficeFormat::Docx), OfficeText::TooLarge);
}

#[test]
fn a_central_directory_past_the_entry_bound_is_refused_before_it_is_parsed() {
    // Crafted central directory with 4,097 headers (even if the EOCD under-declares 1):
    // walking the central directory stops at the 4,097th header before `zip` parses them.
    let build_cd_only = |count: usize, declared: u16| {
        let mut buf = b"PK\x03\x04".to_vec();
        let cd_offset = u32::try_from(buf.len()).expect("offset fits u32");
        for _ in 0..count {
            buf.extend_from_slice(b"PK\x01\x02");
            buf.extend_from_slice(&[0; 42]);
        }
        let cd_size = u32::try_from(count * 46).expect("cd_size fits u32");
        buf.extend_from_slice(b"PK\x05\x06");
        buf.extend_from_slice(&0_u16.to_le_bytes()); // disk number
        buf.extend_from_slice(&0_u16.to_le_bytes()); // disk with CD
        buf.extend_from_slice(&declared.to_le_bytes());
        buf.extend_from_slice(&declared.to_le_bytes());
        buf.extend_from_slice(&cd_size.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0_u16.to_le_bytes()); // comment len
        buf
    };
    let over_cap = build_cd_only(4_097, 1);
    assert_eq!(sniff_office_format(&over_cap), OfficeSniff::TooLarge);
    assert_eq!(read(&over_cap, OfficeFormat::Docx), OfficeText::TooLarge);
    let at_cap = build_cd_only(4_096, 4_096);
    assert_eq!(sniff_office_format(&at_cap), OfficeSniff::Other);
}

#[test]
fn a_zip_or_compound_file_past_the_input_bound_is_too_large_before_it_is_parsed() {
    for mut huge in [build_simple_docx(&["small"]), build_simple_hwp(&["작은"])] {
        // The bytes past the archive's end leave it a document the zip crate would read.
        huge.resize(MAX_EXTRACT_INPUT_BYTES + 1, 0);
        assert_eq!(sniff_office_format(&huge), OfficeSniff::TooLarge);
    }
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.resize(MAX_EXTRACT_INPUT_BYTES + 1, b' ');
    assert_eq!(
        sniff_office_format(&pdf),
        OfficeSniff::Other,
        "a PDF is read as one"
    );
}

#[test]
fn a_reading_told_to_stop_reads_no_further() {
    let paragraph = "가나다라마바사 ".repeat(100);
    let paragraphs: Vec<&str> = std::iter::repeat_n(paragraph.as_str(), 20).collect();
    for (bytes, format) in [
        (build_simple_docx(&paragraphs), OfficeFormat::Docx),
        (build_simple_hwpx(&paragraphs), OfficeFormat::Hwpx),
        (build_simple_hwp(&paragraphs), OfficeFormat::Hwp),
    ] {
        let OfficeText::Text(whole) = read(&bytes, format) else {
            panic!("{format:?} reads");
        };
        assert!(!whole.text.is_empty() && !whole.truncated, "{format:?}");
        let stop = Arc::new(AtomicBool::new(true));
        assert_eq!(
            extract_office_text(&bytes, format, stop),
            OfficeText::Text(ExtractedText {
                text: String::new(),
                truncated: true,
            }),
            "{format:?}"
        );
    }
}

#[test]
fn an_archive_or_compound_file_that_does_not_parse_is_unreadable() {
    assert_eq!(
        read(b"PK\x03\x04 not a zip at all", OfficeFormat::Docx),
        OfficeText::Unreadable
    );
    let readme = build_zip(&[("readme.txt", b"plain")]);
    assert_eq!(read(&readme, OfficeFormat::Hwpx), OfficeText::Unreadable);
    assert_eq!(
        read(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", OfficeFormat::Hwp),
        OfficeText::Unreadable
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
    assert_eq!(sniff_office_format(&hwp), OfficeSniff::Other);
    assert_eq!(read(&hwp, OfficeFormat::Hwp), OfficeText::Unreadable);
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
    huge.resize(MAX_EXTRACT_INPUT_BYTES + 1, 0);
    assert_eq!(read(&huge, OfficeFormat::Docx), OfficeText::TooLarge);
}
