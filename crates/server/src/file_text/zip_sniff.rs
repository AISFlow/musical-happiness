//! Pure-Rust range-based ZIP EOCD and Central Directory sniffer for HWPX detection.
//!
//! Mirrors `apps/web/src/lib/file-viewer/zip-directory.ts` and `formats.ts` without
//! buffering the entire archive: callers read only the tail (`<= 65,557` bytes), the
//! central directory (`<= 4 MiB`), and when needed a tiny local-header slice for a
//! stored 19-byte `mimetype` entry. Handles both standard archives and leading-prefix
//! archives (both `zip -A` adjusted offsets and unadjusted SFX-style offsets).

use std::ops::Range;

use super::cfb::{read_u16_le, read_u32_le};
use super::zip_docs::{HWPX_MIME_TYPE, HWPX_PACKAGE};

/// ZIP End-of-Central-Directory signature (`PK\x05\x06`).
const ZIP_EOCD_SIG: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
/// ZIP Central Directory file-header signature (`PK\x01\x02`).
const ZIP_CD_SIG: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
/// ZIP Local file-header signature (`PK\x03\x04`).
const ZIP_LOCAL_SIG: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
/// Fixed byte length of a ZIP EOCD record without its trailing comment.
const ZIP_EOCD_SIZE: usize = 22;
/// Fixed byte length of a ZIP Central Directory entry header.
const ZIP_CD_ENTRY_SIZE: usize = 46;
/// Fixed byte length of a ZIP Local File Header.
const ZIP_LOCAL_HEADER_SIZE: usize = 30;
/// Compression method 0 (`STORED`, uncompressed).
const ZIP_METHOD_STORED: u16 = 0;
/// Maximum stored `mimetype` candidates probed per archive so crafted duplicates stay O(1).
const MAX_MIMETYPE_CANDIDATES: usize = 4;

/// Tail window scanned for a ZIP EOCD record: 22-byte fixed record + 65,535-byte max comment.
pub(crate) const ZIP_EOCD_SEARCH_BYTES: u64 = 65_535 + 22;
/// Upper bound on central directory bytes read into memory when sniffing a ZIP archive.
pub(crate) const MAX_ZIP_CD_BYTES: u64 = 4 * 1024 * 1024;
/// Initial slice read at a stored `mimetype` entry's local header (covers 30 B header + name +
/// typical extra fields + 19 B payload in a single tiny range read).
pub(crate) const ZIP_LOCAL_PEEK_BYTES: u64 = 512;

/// Validated ZIP End-of-Central-Directory metadata located in an object's tail bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ZipEocd {
    /// Absolute byte offset of the EOCD signature within the stored object.
    pub(crate) eocd_abs: u64,
    /// Number of entries declared in the central directory.
    pub(crate) entry_count: u16,
    /// Central directory byte offset as stored in the EOCD record.
    pub(crate) cd_offset: u64,
    /// Central directory byte length as stored in the EOCD record.
    pub(crate) cd_size: u64,
    /// Implicit leading prefix length (`eocd_abs - cd_offset - cd_size`), zero for standard
    /// archives and `zip -A` adjusted prefixed archives.
    pub(crate) archive_base: u64,
}

impl ZipEocd {
    /// Candidate archive base offsets to probe: `archive_base` first (handles standard,
    /// `zip -A` adjusted, and unadjusted prefixed archives), then `0` when `archive_base > 0`
    /// (handles `zip-directory.ts`-accepted archives with slack bytes between CD and EOCD).
    #[must_use]
    pub(crate) const fn candidate_bases(self) -> [Option<u64>; 2] {
        if self.archive_base == 0 {
            [Some(0), None]
        } else {
            [Some(self.archive_base), Some(0)]
        }
    }

    /// Absolute byte range of the central directory for `base`, guaranteed within `..=eocd_abs`.
    #[must_use]
    pub(crate) fn cd_range(self, base: u64) -> Option<Range<u64>> {
        let start = base.checked_add(self.cd_offset)?;
        let end = start.checked_add(self.cd_size)?;
        (end <= self.eocd_abs).then_some(start..end)
    }
}

/// Result of walking a ZIP central directory for HWPX and Office OOXML indicators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ZipDirectoryVerdict {
    /// Central directory bytes did not match valid `PK\x01\x02` entries.
    Invalid,
    /// Archive declares an Office main part (`docx`/`xlsx`/`pptx`), which takes precedence
    /// over both HWPX and OLE2 CFB in `apps/web/src/lib/file-viewer/formats.ts`.
    OfficePackage,
    /// Archive declares `Contents/content.hpf` without an Office main part, confirming HWPX.
    Hwpx,
    /// Central directory parsed cleanly without Office or `Contents/content.hpf`; holds
    /// absolute local-header offsets of stored 19-byte `mimetype` entries (at most 4).
    CheckMimetype(Vec<u64>),
}

/// Result of inspecting a local file header slice for a stored 19-byte HWPX `mimetype`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocalMimetypePeek {
    /// Local header is valid and the stored payload matches `b"application/hwp+zip"`.
    Matched,
    /// Local header is malformed, out of bounds, or holds different payload bytes.
    NotMatched,
    /// Local header is valid, but large filename/extra fields pushed the 19-byte payload
    /// beyond the peek buffer; caller should fetch this exact 19-byte range and compare.
    NeedPayloadRange(Range<u64>),
}

/// Scans `tail` (covering `tail_start..file_size`) backwards for up to two EOCD candidates:
/// the rightmost header-valid EOCD (matching `zip-directory.ts`) plus, if that candidate does
/// not end at `file_size`, the rightmost exact-EOF candidate (handling comments containing
/// `PK\x05\x06`).
#[must_use]
pub(crate) fn find_eocd_candidates(
    tail: &[u8],
    tail_start: u64,
    file_size: u64,
) -> [Option<ZipEocd>; 2] {
    let Some(last_pos) = tail.len().checked_sub(ZIP_EOCD_SIZE) else {
        return [None, None];
    };
    let eocd_size_u64 = u64::try_from(ZIP_EOCD_SIZE).unwrap_or(22);
    let mut rightmost: Option<ZipEocd> = None;
    let mut exact_eof: Option<ZipEocd> = None;
    for pos in (0..=last_pos).rev() {
        if tail.get(pos..pos + 4) != Some(ZIP_EOCD_SIG.as_slice()) {
            continue;
        }
        let Ok(pos_u64) = u64::try_from(pos) else {
            continue;
        };
        let Some(eocd_abs) = tail_start.checked_add(pos_u64) else {
            continue;
        };
        let Some(comment_len) = read_u16_le(tail, pos + 20).map(u64::from) else {
            continue;
        };
        let Some(candidate) = parse_eocd_at(tail, pos, eocd_abs) else {
            continue;
        };
        let is_exact_eof = eocd_abs
            .checked_add(eocd_size_u64)
            .and_then(|end| end.checked_add(comment_len))
            == Some(file_size);
        if rightmost.is_none() {
            rightmost = Some(candidate);
            if is_exact_eof {
                break;
            }
        } else if is_exact_eof {
            exact_eof = Some(candidate);
            break;
        }
    }
    [rightmost, exact_eof]
}

fn parse_eocd_at(tail: &[u8], pos: usize, eocd_abs: u64) -> Option<ZipEocd> {
    let disk = read_u16_le(tail, pos + 4)?;
    let entry_count = read_u16_le(tail, pos + 10)?;
    let cd_size = u64::from(read_u32_le(tail, pos + 12)?);
    let cd_offset = u64::from(read_u32_le(tail, pos + 16)?);
    if disk != 0 || cd_size > MAX_ZIP_CD_BYTES {
        return None;
    }
    let entry_size_u64 = u64::try_from(ZIP_CD_ENTRY_SIZE).ok()?;
    let min_cd_size = u64::from(entry_count).checked_mul(entry_size_u64)?;
    if cd_size < min_cd_size {
        return None;
    }
    let cd_end = cd_offset.checked_add(cd_size)?;
    if cd_end > eocd_abs {
        return None;
    }
    Some(ZipEocd {
        eocd_abs,
        entry_count,
        cd_offset,
        cd_size,
        archive_base: eocd_abs - cd_end,
    })
}

/// Walks all central directory headers in `cd` (bounded by [`MAX_ZIP_CD_BYTES`]) without
/// allocating entry strings, preserving Office OOXML precedence over HWPX to match
/// `apps/web/src/lib/file-viewer/formats.ts`.
#[must_use]
pub(crate) fn scan_central_directory(
    cd: &[u8],
    entry_count: u16,
    archive_base: u64,
) -> ZipDirectoryVerdict {
    let hwpx_mime_len = u32::try_from(HWPX_MIME_TYPE.len()).unwrap_or(19);
    let min_entries = usize::from(entry_count);
    let scan_to_end = entry_count == u16::MAX;
    let mut pos = 0_usize;
    let mut seen = 0_usize;
    let mut mimetype_offsets = Vec::new();
    let mut is_office_package = false;
    let mut has_hwpx_package = false;

    while seen < min_entries || (scan_to_end && pos < cd.len()) {
        let Some(header_end) = pos.checked_add(ZIP_CD_ENTRY_SIZE) else {
            return ZipDirectoryVerdict::Invalid;
        };
        if header_end > cd.len() || cd.get(pos..pos + 4) != Some(ZIP_CD_SIG.as_slice()) {
            return ZipDirectoryVerdict::Invalid;
        }
        let Some(method) = read_u16_le(cd, pos + 10) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(compressed_size) = read_u32_le(cd, pos + 20) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(uncompressed_size) = read_u32_le(cd, pos + 24) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(name_len) = read_u16_le(cd, pos + 28).map(usize::from) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(extra_len) = read_u16_le(cd, pos + 30).map(usize::from) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(comment_len) = read_u16_le(cd, pos + 32).map(usize::from) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(local_offset) = read_u32_le(cd, pos + 42).map(u64::from) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(name_end) = header_end.checked_add(name_len) else {
            return ZipDirectoryVerdict::Invalid;
        };
        let Some(raw_name) = cd.get(header_end..name_end) else {
            return ZipDirectoryVerdict::Invalid;
        };

        if matches!(
            raw_name,
            b"word/document.xml" | b"xl/workbook.xml" | b"ppt/presentation.xml"
        ) {
            is_office_package = true;
        } else if raw_name == HWPX_PACKAGE.as_bytes() {
            has_hwpx_package = true;
        } else if raw_name == b"mimetype"
            && method == ZIP_METHOD_STORED
            && compressed_size == hwpx_mime_len
            && uncompressed_size == hwpx_mime_len
            && mimetype_offsets.len() < MAX_MIMETYPE_CANDIDATES
            && let Some(abs_offset) = archive_base.checked_add(local_offset)
        {
            mimetype_offsets.push(abs_offset);
        }

        pos = name_end
            .saturating_add(extra_len)
            .saturating_add(comment_len);
        seen += 1;
    }

    if is_office_package {
        ZipDirectoryVerdict::OfficePackage
    } else if has_hwpx_package {
        ZipDirectoryVerdict::Hwpx
    } else {
        ZipDirectoryVerdict::CheckMimetype(mimetype_offsets)
    }
}

/// Checks a slice beginning at `local_abs` for a valid ZIP local header and stored
/// `b"application/hwp+zip"` payload, requesting an exact 19-byte follow-up range only when
/// large local filename or extra fields place the payload past `header_slice`.
#[must_use]
pub(crate) fn inspect_local_mimetype_header(
    header_slice: &[u8],
    local_abs: u64,
    file_size: u64,
) -> LocalMimetypePeek {
    if header_slice.len() < ZIP_LOCAL_HEADER_SIZE
        || header_slice.get(..4) != Some(ZIP_LOCAL_SIG.as_slice())
    {
        return LocalMimetypePeek::NotMatched;
    }
    let Some(name_len) = read_u16_le(header_slice, 26).map(u64::from) else {
        return LocalMimetypePeek::NotMatched;
    };
    let Some(extra_len) = read_u16_le(header_slice, 28).map(u64::from) else {
        return LocalMimetypePeek::NotMatched;
    };
    let header_len_u64 = u64::try_from(ZIP_LOCAL_HEADER_SIZE).unwrap_or(30);
    let payload_len_u64 = u64::try_from(HWPX_MIME_TYPE.len()).unwrap_or(19);
    let Some(rel_payload_start) = header_len_u64
        .checked_add(name_len)
        .and_then(|offset| offset.checked_add(extra_len))
    else {
        return LocalMimetypePeek::NotMatched;
    };
    let Some(abs_payload_start) = local_abs.checked_add(rel_payload_start) else {
        return LocalMimetypePeek::NotMatched;
    };
    let Some(abs_payload_end) = abs_payload_start.checked_add(payload_len_u64) else {
        return LocalMimetypePeek::NotMatched;
    };
    if abs_payload_end > file_size {
        return LocalMimetypePeek::NotMatched;
    }
    if let Ok(rel_start) = usize::try_from(rel_payload_start)
        && let Some(rel_end) = rel_start.checked_add(HWPX_MIME_TYPE.len())
        && let Some(payload) = header_slice.get(rel_start..rel_end)
    {
        return if payload == HWPX_MIME_TYPE {
            LocalMimetypePeek::Matched
        } else {
            LocalMimetypePeek::NotMatched
        };
    }
    LocalMimetypePeek::NeedPayloadRange(abs_payload_start..abs_payload_end)
}
