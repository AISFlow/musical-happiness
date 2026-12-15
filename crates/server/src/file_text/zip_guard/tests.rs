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

fn push_minimal_lfh(out: &mut Vec<u8>, name: &[u8]) -> u32 {
    let offset = u32::try_from(out.len()).expect("lfh offset fits u32");
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0_u16.to_le_bytes()); // flags
    out.extend_from_slice(&0_u16.to_le_bytes()); // compression (stored)
    out.extend_from_slice(&0_u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0_u16.to_le_bytes()); // mod date
    out.extend_from_slice(&0_u32.to_le_bytes()); // crc32
    out.extend_from_slice(&0_u32.to_le_bytes()); // compressed size
    out.extend_from_slice(&0_u32.to_le_bytes()); // uncompressed size
    out.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    out.extend_from_slice(&0_u16.to_le_bytes()); // extra len
    out.extend_from_slice(name);
    offset
}

fn push_central_header(out: &mut Vec<u8>, name: &[u8], lfh_offset: u32) {
    out.extend_from_slice(b"PK\x01\x02");
    out.extend_from_slice(&20_u16.to_le_bytes()); // version made by
    out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0_u16.to_le_bytes()); // flags
    out.extend_from_slice(&0_u16.to_le_bytes()); // compression (stored)
    out.extend_from_slice(&0_u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0_u16.to_le_bytes()); // mod date
    out.extend_from_slice(&0_u32.to_le_bytes()); // crc32
    out.extend_from_slice(&0_u32.to_le_bytes()); // compressed size
    out.extend_from_slice(&0_u32.to_le_bytes()); // uncompressed size
    out.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    out.extend_from_slice(&0_u16.to_le_bytes()); // extra len
    out.extend_from_slice(&0_u16.to_le_bytes()); // comment len
    out.extend_from_slice(&0_u16.to_le_bytes()); // disk number start
    out.extend_from_slice(&0_u16.to_le_bytes()); // internal attrs
    out.extend_from_slice(&0_u32.to_le_bytes()); // external attrs
    out.extend_from_slice(&lfh_offset.to_le_bytes());
    out.extend_from_slice(name);
}

fn push_zip64_eocd_with_extensible(
    out: &mut Vec<u8>,
    declared_files: u64,
    cd_size: u64,
    cd_offset: u64,
    extensible: &[u8],
) -> u64 {
    let offset = u64::try_from(out.len()).expect("offset fits u64");
    let record_size = 44_u64
        .checked_add(u64::try_from(extensible.len()).expect("ext fits u64"))
        .expect("record_size fits u64");
    out.extend_from_slice(b"PK\x06\x06");
    out.extend_from_slice(&record_size.to_le_bytes());
    out.extend_from_slice(&45_u16.to_le_bytes());
    out.extend_from_slice(&45_u16.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&declared_files.to_le_bytes());
    out.extend_from_slice(&declared_files.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(extensible);
    offset
}

fn push_zip32_eocd_custom(
    out: &mut Vec<u8>,
    disk_number: u16,
    entries: u16,
    cd_size: u32,
    cd_offset: u32,
) {
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&disk_number.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes()); // disk with CD
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes()); // comment len
}

/// Builds Altair's Zip32/Zip64 fallback probe:
/// `[LFH][optional CD1][CD2: 1 entry][R2 (n=1, cd=CD2, 98 B ext = R1+L1+E1)][L2->R2][E2(disk_number, no sentinels)]`.
fn build_non_sentinel_zip64_fallback_probe(
    outer_disk_number: u16,
    inner_declared: u64,
    inner_real_cd_entries: Option<usize>,
) -> (Vec<u8>, u64) {
    let mut out = Vec::new();
    let lfh_offset = push_minimal_lfh(&mut out, b"a.txt");

    let (cd1_offset, cd1_size) = if let Some(count) = inner_real_cd_entries {
        let start = u64::try_from(out.len()).expect("cd1 start fits u64");
        for i in 0..count {
            let name = format!("f{i:05}");
            push_central_header(&mut out, name.as_bytes(), lfh_offset);
        }
        let end = u64::try_from(out.len()).expect("cd1 end fits u64");
        (start, end - start)
    } else {
        (4_u64, inner_declared.saturating_mul(46))
    };

    let cd2_offset = u64::try_from(out.len()).expect("cd2 start fits u64");
    push_central_header(&mut out, b"ok.txt", lfh_offset);
    let cd2_size = u64::try_from(out.len()).expect("cd2 end fits u64") - cd2_offset;

    let r2_offset = u64::try_from(out.len()).expect("r2 offset fits u64");
    let r1_offset = r2_offset + 56;
    let mut ext = Vec::with_capacity(98);
    push_zip64_eocd(&mut ext, inner_declared, cd1_size, cd1_offset, 0);
    push_zip64_locator(&mut ext, r1_offset);
    push_zip32_eocd_sentinels(&mut ext, b"");
    assert_eq!(ext.len(), 98, "R1 + L1 + E1 fits in 98 B extensible sector");

    let actual_r2_offset = push_zip64_eocd_with_extensible(&mut out, 1, cd2_size, cd2_offset, &ext);
    assert_eq!(actual_r2_offset, r2_offset);
    push_zip64_locator(&mut out, r2_offset);
    push_zip32_eocd_custom(
        &mut out,
        outer_disk_number,
        1,
        u32::try_from(cd2_size).expect("cd2_size fits u32"),
        u32::try_from(cd2_offset).expect("cd2_offset fits u32"),
    );
    (out, cd1_offset)
}

#[test]
fn non_sentinel_eocd_with_zip64_locator_falls_back_to_reject_inflated_inner_zip64() {
    for outer_disk_number in [1_u16, u16::MAX] {
        let (probe, cd1_offset) =
            build_non_sentinel_zip64_fallback_probe(outer_disk_number, 500_000, None);
        assert!(
            matches!(
                check_zip_entries_slice(&probe, MAX_ZIP_ENTRIES),
                Err(ZipGuardError::TooManyEntries {
                    count: 500_000,
                    max_entries: 4_096,
                })
            ),
            "slice guard must reject inflated inner R1 behind non-sentinel E2 (disk={outer_disk_number})"
        );
        let mut spy = SpySeekReader {
            inner: Cursor::new(probe),
            sought_to_cd: false,
            cd_offset: cd1_offset,
        };
        assert!(
            matches!(
                check_zip_entries_reader(&mut spy, MAX_ZIP_ENTRIES),
                Err(ZipGuardError::TooManyEntries {
                    count: 500_000,
                    max_entries: 4_096,
                })
            ),
            "reader guard must reject inflated inner R1 behind non-sentinel E2 (disk={outer_disk_number})"
        );
        assert!(
            !spy.sought_to_cd,
            "preflight must reject inflated inner R1 before seeking to CD1"
        );
    }
}

#[test]
fn non_sentinel_eocd_fallback_to_real_cd_over_cap_is_rejected_before_zip_archive_new() {
    for (entry_count, cap) in [(65_usize, 64_usize), (4_097_usize, MAX_ZIP_ENTRIES)] {
        let count_u64 = u64::try_from(entry_count).expect("fits u64");
        let cap_u64 = u64::try_from(cap).expect("fits u64");
        let (probe, cd1_offset) =
            build_non_sentinel_zip64_fallback_probe(1, count_u64, Some(entry_count));

        // Prove the probe genuinely triggers `zip 9.9.0`'s Zip32->Zip64 fallback if unguarded.
        if entry_count == 65 {
            let unguarded = zip::ZipArchive::new(Cursor::new(&probe))
                .expect("probe must genuinely fall back to R1 in zip 9.9.0");
            assert_eq!(unguarded.len(), 65);
        }

        assert!(
            matches!(
                open_zip_slice(&probe, cap),
                Err(ZipGuardError::TooManyEntries {
                    count,
                    max_entries,
                }) if count == count_u64 && max_entries == cap_u64
            ),
            "open_zip_slice must reject real-CD fallback with {entry_count} entries at cap {cap}"
        );

        let mut spy = SpySeekReader {
            inner: Cursor::new(probe.clone()),
            sought_to_cd: false,
            cd_offset: cd1_offset,
        };
        assert!(
            matches!(
                check_zip_entries_reader(&mut spy, cap),
                Err(ZipGuardError::TooManyEntries {
                    count,
                    max_entries,
                }) if count == count_u64 && max_entries == cap_u64
            ),
            "check_zip_entries_reader must reject real-CD fallback with {entry_count} entries at cap {cap}"
        );
        assert!(
            !spy.sought_to_cd,
            "preflight must reject {entry_count}-entry real-CD fallback before seeking to CD1"
        );
        assert!(
            matches!(
                open_zip_reader(Cursor::new(probe), cap),
                Err(ZipGuardError::TooManyEntries {
                    count,
                    max_entries,
                }) if count == count_u64 && max_entries == cap_u64
            ),
            "open_zip_reader must reject real-CD fallback with {entry_count} entries at cap {cap}"
        );
    }
}

#[test]
fn non_sentinel_eocd_fallback_to_oversized_zip64_extensible_sector_is_rejected() {
    let over_cap = usize::try_from(MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES + 1).expect("fits usize");

    // Layout 1: R1 (ext = 64 KiB + 1) + L1 + E1 precede CD2 + R2 (ext = 0) + L2 + E2(disk=1).
    let mut sequential = Vec::with_capacity(over_cap + 512);
    let lfh1 = push_minimal_lfh(&mut sequential, b"a.txt");
    let r1_off = push_zip64_eocd(&mut sequential, 0, 0, u64::from(lfh1), over_cap);
    push_zip64_locator(&mut sequential, r1_off);
    push_zip32_eocd_sentinels(&mut sequential, b"");
    let cd2_off = u64::try_from(sequential.len()).expect("cd2 fits u64");
    push_central_header(&mut sequential, b"ok.txt", lfh1);
    let cd2_size = u64::try_from(sequential.len()).expect("cd2 end fits u64") - cd2_off;
    let r2_off = push_zip64_eocd(&mut sequential, 1, cd2_size, cd2_off, 0);
    push_zip64_locator(&mut sequential, r2_off);
    push_zip32_eocd_custom(
        &mut sequential,
        1,
        1,
        u32::try_from(cd2_size).expect("cd2_size fits u32"),
        u32::try_from(cd2_off).expect("cd2_off fits u32"),
    );

    // Layout 2: R1 spans across CD2 + R2 header so L1 + E1 sit inside R2's 42 B extensible sector.
    let mut overlapping = Vec::with_capacity(over_cap + 512);
    let lfh2 = push_minimal_lfh(&mut overlapping, b"a.txt");
    let r1_overlap_off = u64::try_from(overlapping.len()).expect("r1 fits u64");
    // Reserve 56-byte R1 header + `over_cap` pad bytes before CD2 + R2 header.
    overlapping.extend_from_slice(&[0_u8; 56]);
    overlapping.extend(std::iter::repeat_n(0_u8, over_cap));
    let cd2_ov_off = u64::try_from(overlapping.len()).expect("cd2 fits u64");
    push_central_header(&mut overlapping, b"ok.txt", lfh2);
    let cd2_ov_size = u64::try_from(overlapping.len()).expect("cd2 end fits u64") - cd2_ov_off;
    let r2_ov_off = u64::try_from(overlapping.len()).expect("r2 fits u64");
    let l1_ov_off = r2_ov_off + 56;
    // Backfill R1 so `r1_overlap_off + 12 + record_size == l1_ov_off`.
    let r1_record_size = (l1_ov_off - r1_overlap_off) - 12;
    let mut r1_hdr = Vec::with_capacity(56);
    r1_hdr.extend_from_slice(b"PK\x06\x06");
    r1_hdr.extend_from_slice(&r1_record_size.to_le_bytes());
    r1_hdr.extend_from_slice(&45_u16.to_le_bytes());
    r1_hdr.extend_from_slice(&45_u16.to_le_bytes());
    r1_hdr.extend_from_slice(&0_u32.to_le_bytes());
    r1_hdr.extend_from_slice(&0_u32.to_le_bytes());
    r1_hdr.extend_from_slice(&0_u64.to_le_bytes());
    r1_hdr.extend_from_slice(&0_u64.to_le_bytes());
    r1_hdr.extend_from_slice(&0_u64.to_le_bytes());
    r1_hdr.extend_from_slice(&r1_overlap_off.to_le_bytes());
    let r1_start = usize::try_from(r1_overlap_off).expect("fits usize");
    overlapping[r1_start..r1_start + 56].copy_from_slice(&r1_hdr);

    let mut r2_ext = Vec::with_capacity(42);
    push_zip64_locator(&mut r2_ext, r1_overlap_off);
    push_zip32_eocd_sentinels(&mut r2_ext, b"");
    let actual_r2_ov =
        push_zip64_eocd_with_extensible(&mut overlapping, 1, cd2_ov_size, cd2_ov_off, &r2_ext);
    assert_eq!(actual_r2_ov, r2_ov_off);
    push_zip64_locator(&mut overlapping, r2_ov_off);
    push_zip32_eocd_custom(
        &mut overlapping,
        1,
        1,
        u32::try_from(cd2_ov_size).expect("cd2_size fits u32"),
        u32::try_from(cd2_ov_off).expect("cd2_off fits u32"),
    );

    for (label, bytes) in [("sequential", sequential), ("overlapping", overlapping)] {
        // Prove `zip 9.9.0` genuinely falls back to R1 and accepts the >64 KiB extensible sector.
        let unguarded = zip::ZipArchive::new(Cursor::new(&bytes))
            .unwrap_or_else(|e| panic!("{label}: probe must fall back in zip 9.9.0: {e}"));
        assert_eq!(unguarded.len(), 0, "{label}: unguarded probe opens R1");

        assert!(
            matches!(
                open_zip_slice(&bytes, MAX_ZIP_ENTRIES),
                Err(ZipGuardError::InvalidArchive)
            ),
            "{label}: open_zip_slice must reject >64 KiB extensible sector behind non-sentinel E2"
        );
        assert!(
            matches!(
                open_zip_reader(Cursor::new(bytes), MAX_ZIP_ENTRIES),
                Err(ZipGuardError::InvalidArchive)
            ),
            "{label}: open_zip_reader must reject >64 KiB extensible sector behind non-sentinel E2"
        );
    }
}

#[test]
fn embedded_eocd_signature_inside_zip64_extensible_sector_is_refused() {
    let mut out = Vec::new();
    let lfh = push_minimal_lfh(&mut out, b"a.txt");
    let cd_off = u64::try_from(out.len()).expect("cd fits u64");
    push_central_header(&mut out, b"a.txt", lfh);
    let cd_size = u64::try_from(out.len()).expect("cd end fits u64") - cd_off;
    let r_off = push_zip64_eocd_with_extensible(&mut out, 1, cd_size, cd_off, b"padPK\x05\x06pad");
    push_zip64_locator(&mut out, r_off);
    push_zip32_eocd_sentinels(&mut out, b"");

    assert!(
        matches!(
            check_zip_entries_slice(&out, MAX_ZIP_ENTRIES),
            Err(ZipGuardError::InvalidArchive)
        ),
        "Zip64 extensible data sector containing PK\\x05\\x06 must be refused"
    );
    assert!(
        matches!(
            check_zip_entries_reader(&mut Cursor::new(&out), MAX_ZIP_ENTRIES),
            Err(ZipGuardError::InvalidArchive)
        ),
        "reader guard must also refuse Zip64 extensible sector containing PK\\x05\\x06"
    );
}
