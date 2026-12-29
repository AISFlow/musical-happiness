//! Synthetic document fixture builders for unit and integration tests.
//!
//! Generates minimal valid `.docx`, `.hwpx`, `.hwp` (compressed and uncompressed), and
//! `.doc` (CP1252 + UTF-16LE Piece Table) payloads wholly in memory without copying any
//! external user files.

mod compound;

pub use compound::{
    CfbChildStorage, CfbStream, DocPiece, DocProtection, DocTable, build_cfb_v3, build_doc,
};

use std::io::{Cursor, Write as _};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Builds a synthetic ZIP archive from `(entry_name, raw_bytes)` pairs using DEFLATE.
///
/// # Panics
///
/// Panics if writing to the in-memory ZIP archive fails.
#[must_use]
pub fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for &(name, data) in entries {
            writer
                .start_file(name, options)
                .expect("synthetic zip entry starts");
            writer.write_all(data).expect("synthetic zip entry writes");
        }
        writer.finish().expect("synthetic zip finishes");
    }
    cursor.into_inner()
}

/// Builds a minimal synthetic `.docx` containing `word/document.xml` and optional extra parts.
#[must_use]
pub fn build_docx(document_xml: &str, extra_parts: &[(&str, &str)]) -> Vec<u8> {
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(extra_parts.len() + 1);
    entries.push(("word/document.xml", document_xml.as_bytes()));
    for &(name, xml) in extra_parts {
        entries.push((name, xml.as_bytes()));
    }
    build_zip(&entries)
}

/// Builds a simple synthetic `.docx` from plain paragraphs.
#[must_use]
pub fn build_simple_docx(paragraphs: &[&str]) -> Vec<u8> {
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for para in paragraphs {
        body.push_str("<w:p><w:r><w:t>");
        body.push_str(&escape_xml(para));
        body.push_str("</w:t></w:r></w:p>");
    }
    body.push_str("</w:body></w:document>");
    build_docx(&body, &[])
}

/// Builds a synthetic `.hwpx` package with `mimetype`, `Contents/content.hpf`, and numbered sections.
///
/// # Panics
///
/// Panics if writing to the in-memory ZIP archive fails.
#[must_use]
pub fn build_hwpx(sections: &[&str]) -> Vec<u8> {
    build_hwpx_with_parts(sections, &[])
}

/// Builds a synthetic `.hwpx` package with optional extra entries (such as
/// `Contents/header.xml` or `META-INF/manifest.xml`).
///
/// # Panics
///
/// Panics if writing to the in-memory ZIP archive fails.
#[must_use]
pub fn build_hwpx_with_parts(sections: &[&str], extra_parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let deflated =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        writer
            .start_file("mimetype", stored)
            .expect("mimetype entry starts");
        writer
            .write_all(b"application/hwp+zip")
            .expect("mimetype writes");
        writer
            .start_file("Contents/content.hpf", deflated)
            .expect("manifest entry starts");
        writer
            .write_all(b"<opf:package/>")
            .expect("manifest writes");
        for &(name, data) in extra_parts {
            writer
                .start_file(name, deflated)
                .expect("extra hwpx entry starts");
            writer.write_all(data).expect("extra hwpx entry writes");
        }
        for (idx, section_xml) in sections.iter().enumerate() {
            let name = format!("Contents/section{idx}.xml");
            writer
                .start_file(name, deflated)
                .expect("section entry starts");
            writer
                .write_all(section_xml.as_bytes())
                .expect("section writes");
        }
        writer.finish().expect("hwpx finishes");
    }
    cursor.into_inner()
}

/// Builds a synthetic password-encrypted `.hwpx` using ODF `META-INF/manifest.xml`
/// `<odf:encryption-data>` metadata matching Hancom / KS X 6101 encrypted packages.
#[must_use]
pub fn build_encrypted_hwpx() -> Vec<u8> {
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?><odf:manifest xmlns:odf="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><odf:file-entry odf:full-path="Contents/section0.xml"><odf:encryption-data odf:checksum-type="SHA1"><odf:algorithm odf:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc"/></odf:encryption-data></odf:file-entry></odf:manifest>"#;
    build_hwpx_with_parts(
        &["ENCRYPTED_CIPHERTEXT_BYTES"],
        &[("META-INF/manifest.xml", manifest.as_slice())],
    )
}

/// Builds a synthetic password-encrypted `.docx` wrapped in an OLE2 CFB container with
/// `EncryptionInfo` and `EncryptedPackage` streams.
#[must_use]
pub fn build_encrypted_docx_cfb() -> Vec<u8> {
    build_cfb_v3(
        &[
            ("EncryptionInfo", b"\x04\x00\x04\x00\x40\x00\x00\x00"),
            ("EncryptedPackage", b"CIPHERTEXT_OOXML_PACKAGE"),
        ],
        None,
    )
}

/// Builds a simple synthetic `.hwpx` from plain paragraphs in `section0.xml`.
#[must_use]
pub fn build_simple_hwpx(paragraphs: &[&str]) -> Vec<u8> {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">"#,
    );
    for para in paragraphs {
        xml.push_str("<hp:p><hp:run><hp:t>");
        xml.push_str(&escape_xml(para));
        xml.push_str("</hp:t></hp:run></hp:p>");
    }
    xml.push_str("</hs:sec>");
    build_hwpx(&[&xml])
}

/// Encodes one HWP 5.0 record (`tag_id`, `level`, `payload`).
///
/// # Panics
///
/// Panics if `payload.len()` exceeds `u32::MAX`.
#[must_use]
pub fn hwp_record(tag_id: u32, level: u32, payload: &[u8]) -> Vec<u8> {
    let size = u32::try_from(payload.len()).expect("record payload fits u32");
    let mut out = Vec::with_capacity(payload.len() + 8);
    if size < 0x0FFF {
        let header = (tag_id & 0x3FF) | ((level & 0x3FF) << 10) | ((size & 0xFFF) << 20);
        out.extend_from_slice(&header.to_le_bytes());
    } else {
        let header = (tag_id & 0x3FF) | ((level & 0x3FF) << 10) | (0x0FFF_u32 << 20);
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
    }
    out.extend_from_slice(payload);
    out
}

/// Encodes an `HWPTAG_PARA_TEXT` (tag 67) record from UTF-16 code units.
#[must_use]
pub fn hwp_para_text_units(units: &[u16]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(units.len() * 2);
    for &unit in units {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    hwp_record(67, 0, &payload)
}

/// Encodes a plain UTF-8 string into an `HWPTAG_PARA_TEXT` record ending with `0x000D`.
#[must_use]
pub fn hwp_para_text(text: &str) -> Vec<u8> {
    hwp_para_text_at(0, text)
}

/// Encodes a plain UTF-8 string into an `HWPTAG_PARA_TEXT` record at `level`.
#[must_use]
pub fn hwp_para_text_at(level: u32, text: &str) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0x000D);
    let mut payload = Vec::with_capacity(units.len() * 2);
    for unit in units {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    hwp_record(67, level, &payload)
}

/// Encodes an `HWPTAG_PARA_SHAPE` (tag 25) record with optional 0-based outline heading level.
#[must_use]
pub fn hwp_para_shape(outline_level: Option<u32>) -> Vec<u8> {
    let mut payload = vec![0_u8; 42];
    if let Some(level) = outline_level {
        let prop1 = (1_u32 << 23) | ((level & 0x7) << 25);
        payload[0..4].copy_from_slice(&prop1.to_le_bytes());
    }
    hwp_record(25, 0, &payload)
}

/// Encodes an `HWPTAG_PARA_HEADER` (tag 66) record referencing `para_shape_id` and `style_id`.
#[must_use]
pub fn hwp_para_header(level: u32, para_shape_id: u16, style_id: u8) -> Vec<u8> {
    let mut payload = vec![0_u8; 22];
    payload[8..10].copy_from_slice(&para_shape_id.to_le_bytes());
    payload[10] = style_id;
    hwp_record(66, level, &payload)
}

/// Header-row repeat mode for [`hwp_table_records`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwpTableHeader {
    /// Standard data rows without repeating header flag.
    Plain,
    /// First row marked with HWP 5.0 "repeat title row" flag.
    RepeatFirstRow,
}

/// Cell specification for [`hwp_table_records`]: `(row, col, colspan, rowspan, paragraphs)`.
pub type HwpTableCellSpec<'a> = (u16, u16, u16, u16, &'a [&'a str]);

/// Encodes an HWP 5.0 table (`HWPTAG_CTRL_HEADER("tbl ")` + `HWPTAG_TABLE` + cell
/// `HWPTAG_LIST_HEADER` and paragraph records) anchored at `ctrl_level`.
#[must_use]
pub fn hwp_table_records(
    ctrl_level: u32,
    header: HwpTableHeader,
    row_count: u16,
    col_count: u16,
    cells: &[HwpTableCellSpec<'_>],
) -> Vec<u8> {
    let mut out = Vec::new();
    // Anchor paragraph holding extended control 11 ("tbl ").
    let anchor_level = ctrl_level.saturating_sub(1);
    out.extend_from_slice(&hwp_para_header(anchor_level, 0, 0));
    let mut anchor_units = vec![0x000B_u16, 0, 0, 0, 0, 0, 0, 0x000B, 0x000D];
    let mut anchor_bytes = Vec::with_capacity(anchor_units.len() * 2);
    for unit in anchor_units.drain(..) {
        anchor_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&hwp_record(67, ctrl_level, &anchor_bytes));

    // HWPTAG_CTRL_HEADER ("tbl " stored little-endian as b" lbt").
    out.extend_from_slice(&hwp_record(71, ctrl_level, b" lbt"));

    // HWPTAG_TABLE (tag 77).
    let child_level = ctrl_level + 1;
    let mut tbl_payload = vec![0_u8; 18];
    let flags: u32 = match header {
        HwpTableHeader::RepeatFirstRow => 1 << 2,
        HwpTableHeader::Plain => 0,
    };
    tbl_payload[0..4].copy_from_slice(&flags.to_le_bytes());
    tbl_payload[4..6].copy_from_slice(&row_count.to_le_bytes());
    tbl_payload[6..8].copy_from_slice(&col_count.to_le_bytes());
    out.extend_from_slice(&hwp_record(77, child_level, &tbl_payload));

    for &(row, col, colspan, rowspan, paragraphs) in cells {
        let mut list_hdr = vec![0_u8; 26];
        let para_count = u16::try_from(paragraphs.len().max(1)).unwrap_or(u16::MAX);
        list_hdr[0..2].copy_from_slice(&para_count.to_le_bytes());
        list_hdr[8..10].copy_from_slice(&col.to_le_bytes());
        list_hdr[10..12].copy_from_slice(&row.to_le_bytes());
        list_hdr[12..14].copy_from_slice(&colspan.to_le_bytes());
        list_hdr[14..16].copy_from_slice(&rowspan.to_le_bytes());
        out.extend_from_slice(&hwp_record(72, child_level, &list_hdr));
        for &para in paragraphs {
            out.extend_from_slice(&hwp_para_header(child_level, 0, 0));
            out.extend_from_slice(&hwp_para_text_at(child_level + 1, para));
        }
    }
    out
}

/// Builds a synthetic HWP 5.0 OLE2 file from `flags` and raw `BodyText/Section*` payloads.
///
/// When bit 0 (`0x01`) of `flags` is set, each section payload is raw-DEFLATE compressed.
#[must_use]
pub fn build_hwp(flags: u32, sections: &[&[u8]]) -> Vec<u8> {
    build_hwp_with_doc_info(flags, None, sections)
}

/// Builds a synthetic HWP 5.0 OLE2 file with an optional `DocInfo` stream.
#[must_use]
pub fn build_hwp_with_doc_info(flags: u32, doc_info: Option<&[u8]>, sections: &[&[u8]]) -> Vec<u8> {
    let mut file_header = vec![0_u8; 256];
    file_header[..17].copy_from_slice(b"HWP Document File");
    file_header[32..36].copy_from_slice(&0x0500_0000_u32.to_le_bytes());
    file_header[36..40].copy_from_slice(&flags.to_le_bytes());

    let compressed = (flags & 1) != 0;
    let encoded_doc_info = doc_info.map(|raw| {
        if compressed {
            deflate_raw(raw)
        } else {
            raw.to_vec()
        }
    });
    let encoded_sections: Vec<(String, Vec<u8>)> = sections
        .iter()
        .enumerate()
        .map(|(idx, raw)| {
            let bytes = if compressed {
                deflate_raw(raw)
            } else {
                (*raw).to_vec()
            };
            (format!("Section{idx}"), bytes)
        })
        .collect();

    let mut root_streams: Vec<(&str, &[u8])> = vec![("FileHeader", file_header.as_slice())];
    if let Some(ref di) = encoded_doc_info {
        root_streams.push(("DocInfo", di.as_slice()));
    }
    let section_refs: Vec<(&str, &[u8])> = encoded_sections
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    build_cfb_v3(&root_streams, Some(("BodyText", &section_refs)))
}

/// Builds a simple compressed synthetic `.hwp` containing plain paragraphs.
#[must_use]
pub fn build_simple_hwp(paragraphs: &[&str]) -> Vec<u8> {
    let mut section = Vec::new();
    for para in paragraphs {
        section.extend_from_slice(&hwp_para_text(para));
    }
    build_hwp(1, &[&section])
}

fn deflate_raw(raw: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(raw).expect("deflate writes");
    encoder.finish().expect("deflate finishes")
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}
