//! Regression tests for the shared pre-open ZIP entry-count and Zip64 EOCD guard.

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;

use super::{ZipGuardError, check_zip_entries_reader, check_zip_entries_slice};
use crate::file_text::fixtures::build_simple_docx;
use crate::file_text::normalize::TextCollector;
use crate::file_text::zip_docs::{MAX_ZIP_ENTRIES, extract_zip_reader};
use crate::file_text::{
    ExtractDocumentError, OfficeFormat, OfficeSniff, OfficeText, ReadWorkbookError,
    extract_document, extract_office_text, read_workbook, sniff_office_format,
};

/// Builds a compact ZIP starting with `PK\x03\x04` and ending with a valid Zip64 EOCD +
/// Zip64 Locator + Zip32 EOCD whose `number_of_files` is inflated to `declared_files`
/// without any actual central-directory headers.
pub(crate) fn build_crafted_zip64_inflated_eocd(declared_files: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    // Prefix with a local file header signature so format sniffers treat it as a ZIP.
    out.extend_from_slice(b"PK\x03\x04");
    out.extend_from_slice(&[0_u8; 26]);

    let z64_offset = u64::try_from(out.len()).expect("offset fits u64");
    let cd_size = declared_files.saturating_mul(46);

    // Zip64 End of Central Directory Record (56 bytes, APPNOTE 4.3.14).
    out.extend_from_slice(b"PK\x06\x06");
    out.extend_from_slice(&44_u64.to_le_bytes()); // record size (56 - 12)
    out.extend_from_slice(&45_u16.to_le_bytes()); // version made by
    out.extend_from_slice(&45_u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk number
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk with CD
    out.extend_from_slice(&declared_files.to_le_bytes()); // entries on this disk
    out.extend_from_slice(&declared_files.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes()); // CD size
    out.extend_from_slice(&4_u64.to_le_bytes()); // CD offset

    // Zip64 End of Central Directory Locator (20 bytes, APPNOTE 4.3.15).
    out.extend_from_slice(b"PK\x06\x07");
    out.extend_from_slice(&0_u32.to_le_bytes()); // disk with Zip64 EOCD
    out.extend_from_slice(&z64_offset.to_le_bytes()); // offset of Zip64 EOCD
    out.extend_from_slice(&1_u32.to_le_bytes()); // total disks

    // Zip32 End of Central Directory Record (22 bytes, APPNOTE 4.3.16).
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0_u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0_u16.to_le_bytes()); // disk with CD
    out.extend_from_slice(&u16::MAX.to_le_bytes()); // entries on disk (Zip64 sentinel)
    out.extend_from_slice(&u16::MAX.to_le_bytes()); // total entries (Zip64 sentinel)
    out.extend_from_slice(&u32::MAX.to_le_bytes()); // CD size (Zip64 sentinel)
    out.extend_from_slice(&u32::MAX.to_le_bytes()); // CD offset (Zip64 sentinel)
    out.extend_from_slice(&0_u16.to_le_bytes()); // comment length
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

    // Every slice-based call site must return its entry-limit error rather than a generic
    // invalid/corrupt archive error from `ZipArchive::new`.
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

    // Seekable reader site (`zip_docs::extract_zip_reader`) must reject without seeking
    // to the fake central directory offset 4.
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
fn valid_docx_passes_seekable_reader_guard_and_extracts_text() {
    let docx = build_simple_docx(&["Pre-open ZIP guard works"]);
    let mut budget = 1024 * 1024;
    let mut out = TextCollector::new();
    assert!(extract_zip_reader(Cursor::new(docx), &mut budget, &mut out));
    assert!(out.finish().text.contains("Pre-open ZIP guard works"));
}
