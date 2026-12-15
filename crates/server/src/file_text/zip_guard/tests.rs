//! Regression tests for the shared pre-open ZIP entry-count, Zip64, and CD-walk guard.

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write as _};
use std::sync::Arc;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{
    MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES, ZipGuardError, check_zip_entries_reader,
    check_zip_entries_slice, open_zip_reader, open_zip_slice,
};
use crate::file_text::fixtures::build_simple_docx;
use crate::file_text::normalize::TextCollector;
use crate::file_text::zip_docs::{MAX_ZIP_ENTRIES, extract_zip_reader};
use crate::file_text::{
    ExtractDocumentError, OfficeFormat, OfficeSniff, OfficeText, ReadWorkbookError,
    extract_document, extract_office_text, read_workbook, sniff_office_format,
};

fn push_zip64_eocd(
    out: &mut Vec<u8>,
    declared_files: u64,
    cd_size: u64,
    cd_offset: u64,
    extensible_len: usize,
) -> u64 {
    let offset = u64::try_from(out.len()).expect("offset fits u64");
    let record_size = 44_u64
        .checked_add(u64::try_from(extensible_len).expect("ext fits u64"))
        .expect("record_size fits u64");
    out.extend_from_slice(b"PK\x06\x06");
    out.extend_from_slice(&record_size.to_le_bytes());
    out.extend_from_slice(&45_u16.to_le_bytes()); // version made by
    out.extend_from_slice(&45_u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk number
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk with CD
    out.extend_from_slice(&declared_files.to_le_bytes()); // entries on disk
    out.extend_from_slice(&declared_files.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend(std::iter::repeat_n(0_u8, extensible_len));
    offset
}

fn push_zip64_locator(out: &mut Vec<u8>, z64_offset: u64) {
    out.extend_from_slice(b"PK\x06\x07");
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk with Zip64 EOCD
    out.extend_from_slice(&z64_offset.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes()); // total disks
}

fn push_zip32_eocd_sentinels(out: &mut Vec<u8>, comment: &[u8]) {
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&u16::MAX.to_le_bytes());
    out.extend_from_slice(&u16::MAX.to_le_bytes());
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    let len = u16::try_from(comment.len()).expect("comment fits u16");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(comment);
}

fn build_stored_zip(entries: &[(&str, &[u8])], comment: Option<&[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut zw = ZipWriter::new(Cursor::new(&mut out));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, data) in entries {
            zw.start_file(*name, opts).expect("start file");
            zw.write_all(data).expect("write data");
        }
        if let Some(comment) = comment {
            zw.set_raw_comment(comment.to_vec().into_boxed_slice())
                .expect("set raw zip comment");
        }
        zw.finish().expect("finish zip");
    }
    out
}

/// Builds a compact ZIP starting with `PK\x03\x04` and ending with a valid Zip64 EOCD +
/// Zip64 Locator + Zip32 EOCD whose `number_of_files` is inflated to `declared_files`
/// without any actual central-directory headers.
pub(crate) fn build_crafted_zip64_inflated_eocd(declared_files: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    // Prefix with a local file header signature so format sniffers treat it as a ZIP.
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&[0_u8; 26]);

    let cd_size = declared_files.saturating_mul(46);
    let z64_offset = push_zip64_eocd(&mut out, declared_files, cd_size, 4, 0);
    push_zip64_locator(&mut out, z64_offset);
    push_zip32_eocd_sentinels(&mut out, b"");
    out
}

/// Seekable reader spy verifying the pre-open guard refuses a Zip64 bomb before
/// `ZipArchive::new` ever seeks to the fake central-directory offset.
struct SpySeekReader {
    inner: Cursor<Vec<u8>>,
    sought_to_cd: bool,
    cd_offset: u64,
}

impl Read for SpySeekReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Seek for SpySeekReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = self.inner.seek(pos)?;
        if next == self.cd_offset {
            self.sought_to_cd = true;
        }
        Ok(next)
    }
}

#[test]
fn crafted_zip64_eocd_inflated_entry_count_is_rejected_before_zip_archive_new() {
    let declared = 500_000_u64;
    let bomb = build_crafted_zip64_inflated_eocd(declared);

    assert!(
        matches!(
            check_zip_entries_slice(&bomb, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries {
                count: 500_000,
                max_entries: 4_096,
            })
        ),
        "slice guard must reject inflated Zip64 EOCD entry count"
    );

    assert_eq!(
        extract_document(&bomb),
        Err(ExtractDocumentError::LimitsExceeded),
        "document extractor must reject inflated Zip64 EOCD before ZipArchive::new"
    );
    assert_eq!(
        read_workbook(&bomb, None),
        Err(ReadWorkbookError::Unpacked),
        "xlsx_structured must reject inflated Zip64 EOCD before ZipArchive::new"
    );
    assert_eq!(
        sniff_office_format(&bomb),
        OfficeSniff::TooLarge,
        "office sniffer must reject inflated Zip64 EOCD before ZipArchive::new"
    );
    assert_eq!(
        extract_office_text(&bomb, OfficeFormat::Docx, Arc::default()),
        OfficeText::TooLarge,
        "office extractor must reject inflated Zip64 EOCD before ZipArchive::new"
    );

    let mut spy = SpySeekReader {
        inner: Cursor::new(bomb.clone()),
        sought_to_cd: false,
        cd_offset: 4,
    };
    assert!(matches!(
        check_zip_entries_reader(&mut spy, MAX_ZIP_ENTRIES),
        Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
    ));
    assert!(
        !spy.sought_to_cd,
        "pre-open reader guard must reject before seeking to central directory"
    );

    let mut budget = 1024 * 1024;
    let mut out = TextCollector::new();
    assert!(!extract_zip_reader(
        Cursor::new(bomb),
        &mut budget,
        &mut out
    ));
}

#[test]
fn decoy_trailing_eocd_after_inflated_zip64_eocd_is_also_rejected() {
    let mut cloaked = build_crafted_zip64_inflated_eocd(500_000);
    // Append a decoy Zip32 EOCD at EOF claiming 0 entries at offset 0.
    cloaked.extend_from_slice(b"PK\x05\x06");
    cloaked.extend_from_slice(&[0_u8; 18]);

    assert!(
        matches!(
            check_zip_entries_slice(&cloaked, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
        ),
        "decoy EOCD must not mask an earlier inflated Zip64 EOCD"
    );
}

#[test]
fn decoy_zip64_eocd_inside_outer_eocd_comment_with_trailing_byte_is_rejected() {
    // Build a valid outer archive whose exact-EOF EOCD comment embeds:
    //   [Zip64 EOCD (inflated n=500_000)][locator][inner EOCD (comment_len=0)][1 byte]
    // `zip 9.9.0` uses `<= file_len` so it picks the inner EOCD first unless preflight
    // inspects every fitting EOCD candidate.
    let base = build_stored_zip(&[("hello.txt", b"world")], None);
    let comment_base_offset = u64::try_from(base.len()).expect("len fits u64");

    let mut comment = Vec::new();
    let inner_z64_offset = comment_base_offset + u64::try_from(comment.len()).expect("u64");
    push_zip64_eocd(&mut comment, 500_000, 500_000 * 46, 0, 0);
    push_zip64_locator(&mut comment, inner_z64_offset);
    push_zip32_eocd_sentinels(&mut comment, b"");
    comment.push(0xFF); // 1 trailing byte so inner EOCD has pos + 22 < file_len

    let crafted = build_stored_zip(&[("hello.txt", b"world")], Some(&comment));
    assert!(
        matches!(
            check_zip_entries_slice(&crafted, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
        ),
        "decoy inflated Zip64 EOCD inside outer comment must fail preflight"
    );
    assert!(
        matches!(
            check_zip_entries_reader(&mut Cursor::new(&crafted), MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
        ),
        "reader preflight must also reject decoy Zip64 EOCD inside outer comment"
    );
}

#[test]
fn shifted_zip64_fallback_record_ending_at_locator_is_rejected() {
    // Locator points to a benign n=1 Zip64 record at offset 30 that fails length check,
    // while a second Zip64 record with inflated n=500_000 ends right at `locator_pos`.
    let mut shifted_bomb = Vec::new();
    shifted_bomb.extend_from_slice(b"PK\x03\x04");
    shifted_bomb.extend_from_slice(&[0_u8; 26]);
    let benign_offset = push_zip64_eocd(&mut shifted_bomb, 1, 46, 0, 0);
    shifted_bomb.extend_from_slice(&[0_u8; 32]); // gap so benign record does not end at locator
    let _fallback_offset = push_zip64_eocd(&mut shifted_bomb, 500_000, 500_000 * 46, 0, 0);
    push_zip64_locator(&mut shifted_bomb, benign_offset);
    push_zip32_eocd_sentinels(&mut shifted_bomb, b"");

    assert!(
        matches!(
            check_zip_entries_slice(&shifted_bomb, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
        ),
        "shifted Zip64 fallback bomb ending at locator must fail preflight"
    );
    assert!(
        matches!(
            check_zip_entries_reader(&mut Cursor::new(&shifted_bomb), MAX_ZIP_ENTRIES),
            Err(ZipGuardError::TooManyEntries { count: 500_000, .. })
        ),
        "reader preflight must reject shifted Zip64 fallback bomb"
    );

    // Even when the shifted fallback record claims n=1, locator mismatch must be refused.
    let mut shifted_benign = Vec::new();
    shifted_benign.extend_from_slice(b"PK\x03\x04");
    shifted_benign.extend_from_slice(&[0_u8; 26]);
    let benign_off2 = push_zip64_eocd(&mut shifted_benign, 1, 46, 0, 0);
    shifted_benign.extend_from_slice(&[0_u8; 16]);
    let _fallback_off2 = push_zip64_eocd(&mut shifted_benign, 1, 46, 0, 0);
    push_zip64_locator(&mut shifted_benign, benign_off2);
    push_zip32_eocd_sentinels(&mut shifted_benign, b"");
    assert!(
        matches!(
            check_zip_entries_slice(&shifted_benign, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::InvalidArchive)
        ),
        "shifted Zip64 record where locator points elsewhere must be refused"
    );
}

#[test]
fn valid_archive_with_trailing_bytes_after_eocd_comment_passes_and_opens() {
    let mut bytes = build_stored_zip(
        &[("a.txt", b"alpha"), ("b.txt", b"beta")],
        Some(b"normal archive comment"),
    );
    bytes.extend_from_slice(b"\x00trailing-signature-bytes-after-comment");

    let archive = open_zip_slice(&bytes, 64).expect("trailing-bytes ZIP must pass slice guard");
    assert_eq!(archive.len(), 2);

    let reader_archive =
        open_zip_reader(Cursor::new(bytes), 64).expect("trailing-bytes ZIP must pass reader guard");
    assert_eq!(reader_archive.len(), 2);
}

#[test]
fn oversized_zip64_extensible_data_sector_is_rejected_before_zip_archive_new() {
    let over_cap = usize::try_from(MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES + 1).expect("fits usize");
    let mut out = Vec::with_capacity(over_cap + 256);
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&[0_u8; 26]);
    let z64_offset = push_zip64_eocd(&mut out, 1, 46, 0, over_cap);
    push_zip64_locator(&mut out, z64_offset);
    push_zip32_eocd_sentinels(&mut out, b"");

    assert!(
        matches!(
            check_zip_entries_slice(&out, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::InvalidArchive)
        ),
        "Zip64 record_size > 44 + 64 KiB must be rejected before ZipArchive::new"
    );
    assert!(
        matches!(
            check_zip_entries_reader(&mut Cursor::new(&out), MAX_ZIP_ENTRIES),
            Err(ZipGuardError::InvalidArchive)
        ),
        "reader preflight must also reject oversized Zip64 extensible sector"
    );
}

#[test]
fn outer_archive_storing_uncompressed_pk0102_payload_and_nested_zip_passes() {
    // 1. Payload containing 100 literal `PK\x01\x02` signatures (> cap 64).
    let raw_sigs = b"PK\x01\x02xxxx".repeat(100);

    // 2. Uncompressed nested ZIP containing 80 real entries (> cap 64) plus its own EOCD.
    let nested_names: Vec<String> = (0..80).map(|i| format!("inner_{i:03}.txt")).collect();
    let nested_entries: Vec<(&str, &[u8])> = nested_names
        .iter()
        .map(|name| (name.as_str(), b"inner payload".as_slice()))
        .collect();
    let nested_zip = build_stored_zip(&nested_entries, None);

    let outer = build_stored_zip(
        &[("sigs.bin", &raw_sigs), ("nested.zip", &nested_zip)],
        None,
    );

    let archive =
        open_zip_slice(&outer, 64).expect("outer 2-entry archive with nested ZIP must pass");
    assert_eq!(archive.len(), 2);

    let reader_archive = open_zip_reader(Cursor::new(outer), 64)
        .expect("reader guard must accept outer 2-entry archive with nested ZIP");
    assert_eq!(reader_archive.len(), 2);

    // By contrast, an outer archive whose own CD has 65 entries MUST still be refused at cap 64.
    let many_names: Vec<String> = (0..65).map(|i| format!("entry_{i:03}.txt")).collect();
    let many_entries: Vec<(&str, &[u8])> = many_names
        .iter()
        .map(|name| (name.as_str(), b"x".as_slice()))
        .collect();
    let too_many = build_stored_zip(&many_entries, None);
    assert!(
        matches!(
            open_zip_slice(&too_many, 64),
            Err(ZipGuardError::TooManyEntries {
                count: 65,
                max_entries: 64
            })
        ),
        "outer archive with 65 real CD entries must fail at cap 64"
    );
}

#[test]
fn valid_docx_passes_seekable_reader_guard_and_extracts_text() {
    let docx = build_simple_docx(&["Pre-open ZIP guard works"]);
    let mut budget = 1024 * 1024;
    let mut out = TextCollector::new();
    assert!(extract_zip_reader(Cursor::new(docx), &mut budget, &mut out));
    assert!(out.finish().text.contains("Pre-open ZIP guard works"));
}
