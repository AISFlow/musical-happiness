//! Unit tests for Zotero `.prop` XML and bounded `.zip` extraction.

use std::io::{Cursor, Write as _};

use base64::Engine as _;

use super::{
    ZOTERO_B64_SUFFIX, ZoteroZipError, decode_zotero_entry_name, extract_pdf_from_zotero_zip,
    is_zotero_or_os_junk, parse_zotero_prop, validate_safe_entry_path,
};
use crate::app::import::zip_name::Unmarked;

#[test]
fn zb64_decodes_utf8_korean_and_slashes_before_path_split() {
    let raw_b64 = format!(
        "{}{ZOTERO_B64_SUFFIX}",
        base64::engine::general_purpose::STANDARD.encode("한국어_논문.pdf")
    );
    let decoded = decode_zotero_entry_name(raw_b64.as_bytes(), 0, Unmarked::Utf8).unwrap();
    assert_eq!(decoded, "한국어_논문.pdf");
}

#[test]
fn zotero_prop_parses_with_quick_xml() {
    let xml =
        br#"<properties version="1"><mtime>1733500000000</mtime><hash>abc123</hash></properties>"#;
    let prop = parse_zotero_prop(xml).expect("prop");
    assert_eq!(prop.mtime_ms, Some(1_733_500_000_000));
    assert_eq!(prop.hash.as_deref(), Some("abc123"));
}

#[test]
fn zip_slip_and_os_junk_are_handled_strictly() {
    assert!(matches!(
        validate_safe_entry_path("../etc/passwd"),
        Err(ZoteroZipError::ZipSlip)
    ));
    assert!(matches!(
        validate_safe_entry_path("/abs/file.pdf"),
        Err(ZoteroZipError::ZipSlip)
    ));
    assert!(matches!(
        validate_safe_entry_path("C:evil.pdf"),
        Err(ZoteroZipError::ZipSlip)
    ));
    assert!(validate_safe_entry_path("1: Introduction.pdf").is_ok());
    assert!(is_zotero_or_os_junk("__MACOSX/paper.pdf"));
    assert!(is_zotero_or_os_junk("._paper.pdf"));
    assert!(is_zotero_or_os_junk(".DS_Store"));
    assert!(is_zotero_or_os_junk("Thumbs.db"));
    assert!(is_zotero_or_os_junk("desktop.ini"));
    assert!(is_zotero_or_os_junk(".zotero-ft-info"));
}

/// Builds a valid single-entry DEFLATE ZIP whose compressed entry payload has
/// `trailing_padding` junk bytes appended after the DEFLATE end-of-block marker,
/// inflating `entry.compressed_size()` in both headers while `flate2` consumes only
/// the short leading DEFLATE stream.
fn build_trailing_padded_deflate_zip(
    name: &str,
    uncompressed: &[u8],
    trailing_padding: usize,
) -> Vec<u8> {
    let mut base = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut base));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file(name, opts).expect("start file");
        zw.write_all(uncompressed).expect("write payload");
        zw.finish().expect("finish zip");
    }
    // Locate central directory header (`PK\x01\x02`) and EOCD (`PK\x05\x06`).
    let cd_pos = base
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("CD header");
    let eocd_pos = base
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .expect("EOCD");
    let old_comp = u32::from_le_bytes([base[18], base[19], base[20], base[21]]);
    let pad_u32 = u32::try_from(trailing_padding).expect("pad fits u32");
    let new_comp = old_comp.checked_add(pad_u32).expect("comp fits u32");

    let mut out = Vec::with_capacity(base.len() + trailing_padding);
    out.extend_from_slice(&base[..cd_pos]);
    out.extend(std::iter::repeat_n(0xAA_u8, trailing_padding));
    let new_cd_pos = u32::try_from(out.len()).expect("cd offset fits u32");
    out.extend_from_slice(&base[cd_pos..]);

    // Patch compressed_size in Local File Header (offset 18) and CD Header (offset +20).
    out[18..22].copy_from_slice(&new_comp.to_le_bytes());
    let cd_start = usize::try_from(new_cd_pos).expect("usize");
    out[cd_start + 20..cd_start + 24].copy_from_slice(&new_comp.to_le_bytes());
    // Patch cd_offset in EOCD (offset +16).
    let new_eocd_pos = eocd_pos + trailing_padding;
    out[new_eocd_pos + 16..new_eocd_pos + 20].copy_from_slice(&new_cd_pos.to_le_bytes());
    out
}

#[test]
fn zotero_trailing_padded_deflate_ratio_bombs_and_prefetch_window_bomb_are_rejected() {
    // 1. Large 4 MiB bomb padded by 64 KiB (header ratio ~60:1, real DEFLATE ratio ~1000:1).
    let mut bomb_pdf = b"%PDF-1.7\n".to_vec();
    bomb_pdf.resize(4 * 1024 * 1024, 0);
    let padded_zip = build_trailing_padded_deflate_zip("paper.pdf", &bomb_pdf, 64 * 1024);
    assert_eq!(
        extract_pdf_from_zotero_zip(&padded_zip).unwrap_err(),
        ZoteroZipError::ZipBomb,
        "trailing-padded 4 MiB DEFLATE bomb must be caught"
    );

    // 2. Near-limit 256 KiB bomb padded by 4 KiB — entirely inside `BufReader`'s 8 KiB
    // prefetch window! A reader-level counter below `BufReader` saw ~4.3 KiB read (~60:1),
    // masking the >900:1 real DEFLATE ratio; exact `DeflateDecoder::total_in()` catches it.
    let mut prefetch_bomb = b"%PDF-1.7\n".to_vec();
    prefetch_bomb.resize(256 * 1024, 0);
    let prefetch_zip = build_trailing_padded_deflate_zip("prefetch.pdf", &prefetch_bomb, 4 * 1024);
    assert_eq!(
        extract_pdf_from_zotero_zip(&prefetch_zip).unwrap_err(),
        ZoteroZipError::ZipBomb,
        "4 KiB trailing-padded DEFLATE bomb inside 8 KiB BufReader prefetch window must be caught"
    );

    // 3. Normal Deflated and Stored PDF archives extract cleanly, and bad CRC32 fails.
    let valid_pdf = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n";
    let valid_zip = build_trailing_padded_deflate_zip("article.pdf", valid_pdf, 0);
    let extracted = extract_pdf_from_zotero_zip(&valid_zip).expect("valid deflated Zotero PDF");
    assert_eq!(extracted.filename, "article.pdf");
    assert_eq!(extracted.bytes, valid_pdf);

    let mut stored_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut stored_zip));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("stored.pdf", opts).expect("start stored");
        zw.write_all(valid_pdf).expect("write stored");
        zw.finish().expect("finish stored");
    }
    let stored = extract_pdf_from_zotero_zip(&stored_zip).expect("valid stored Zotero PDF");
    assert_eq!(stored.filename, "stored.pdf");
    assert_eq!(stored.bytes, valid_pdf);

    // Flip CRC32 in CD header of `valid_zip` -> must be rejected as InvalidArchive.
    let mut bad_crc = valid_zip;
    let cd_pos = bad_crc
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("CD header");
    bad_crc[cd_pos + 16] ^= 0xFF;
    assert!(
        matches!(
            extract_pdf_from_zotero_zip(&bad_crc),
            Err(ZoteroZipError::InvalidArchive(_))
        ),
        "corrupted CRC32 must be rejected"
    );

    // 4. Crafted Zip64 EOCD inflated entry count is rejected before ZipArchive::new.
    let zip64_bomb = crate::file_text::zip_guard::tests::build_crafted_zip64_inflated_eocd(500_000);
    assert_eq!(
        extract_pdf_from_zotero_zip(&zip64_bomb).unwrap_err(),
        ZoteroZipError::TooManyEntries { count: 500_000 },
        "Zotero parser must reject inflated Zip64 EOCD before ZipArchive::new"
    );
}
