//! EOCD, Zip64 locator, and Zip64 EOCD record inspection for [`super::validate_zip_structure`].

use std::io::{Read, Seek, SeekFrom};

use memchr::memmem;

use super::{CDFH_MIN_BYTES_U64, CENTRAL_HEADER, MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES, ZipGuardError};

/// End of Central Directory signature (APPNOTE 4.3.16, 22 bytes + up to 65,535-byte comment).
pub(super) const EOCD_SIGNATURE: &[u8; 4] = b"PK\x05\x06";

/// Zip64 End of Central Directory Locator signature (APPNOTE 4.3.15, 20 bytes).
pub(super) const ZIP64_LOCATOR_SIGNATURE: &[u8; 4] = b"PK\x06\x07";

/// Zip64 End of Central Directory Record signature (APPNOTE 4.3.14, >= 56 bytes).
const ZIP64_EOCD_SIGNATURE: &[u8; 4] = b"PK\x06\x06";

/// Fixed size of a Zip32 EOCD record without its trailing comment.
pub(super) const EOCD_MIN_BYTES: usize = 22;

/// Fixed size of a Zip64 EOCD locator immediately preceding the EOCD record.
pub(super) const ZIP64_LOCATOR_BYTES: usize = 20;

/// Minimum size of a Zip64 EOCD record (signature through CD offset).
const ZIP64_EOCD_MIN_BYTES: usize = 56;
const ZIP64_EOCD_MIN_BYTES_U64: u64 = 56;

/// Size of the Zip64 EOCD signature (4) plus `record_size` field (8).
const ZIP64_RECORD_OVERHEAD: u64 = 12;

/// Minimum Zip64 EOCD `record_size` value (`56 - 12`, APPNOTE 4.3.14).
const ZIP64_RECORD_MIN_SIZE: u64 = 44;

/// Maximum total size of an accepted Zip64 EOCD record (`12 + 44 + 64 KiB`).
const ZIP64_EOCD_MAX_BYTES: u64 =
    ZIP64_RECORD_OVERHEAD + ZIP64_RECORD_MIN_SIZE + MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES;

/// Backwards EOCD search window covering and slightly exceeding `zip 9.9.0`'s scan window.
pub(super) const EOCD_SEARCH_WINDOW_BYTES: u64 = 65_536 + 64;

/// Maximum tail window read into memory (EOCD search window plus preceding Zip64 locator).
pub(super) const MAX_EOCD_TAIL_BYTES: u64 = EOCD_SEARCH_WINDOW_BYTES + 20;

#[derive(Debug, Clone, Copy)]
pub(super) struct Zip32Eocd {
    pub(super) disk_number: u16,
    pub(super) disk_with_cd: u16,
    pub(super) disk_entries: u16,
    pub(super) total_entries: u16,
    pub(super) cd_size: u32,
    pub(super) cd_offset: u32,
    pub(super) comment_len: usize,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Zip64Locator {
    pub(super) disk_with_cd: u32,
    pub(super) eocd64_offset: u64,
    pub(super) total_disks: u32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Zip64Record {
    pub(super) record_size: u64,
    pub(super) disk_number: u32,
    pub(super) disk_with_cd: u32,
    pub(super) disk_entries: u64,
    pub(super) total_entries: u64,
    pub(super) cd_size: u64,
    pub(super) cd_offset: u64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CandidateCd {
    pub(super) declared: u64,
    pub(super) cd_start: u64,
    pub(super) cd_size: u64,
    pub(super) cd_end_limit: u64,
    pub(super) abuts: bool,
}

pub(super) struct TailWindow<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) start: u64,
    pub(super) file_len: u64,
}

struct MatchedZip64Record {
    offset: u64,
    record: Zip64Record,
    has_embedded_eocd: bool,
}

/// Matches `zip 9.9.0`'s `Zip32CentralDirectoryEnd::may_be_zip64` branch so preflight
/// selects Zip64 vs Zip32 in exact lockstep with `ZipArchive::new`.
pub(super) const fn may_be_zip64(eocd: &Zip32Eocd) -> bool {
    eocd.total_entries == u16::MAX || eocd.cd_size == u32::MAX || eocd.cd_offset == u32::MAX
}

/// Inspects a `PK\x06\x07` Zip64 locator preceding a non-sentinel EOCD for Zip64 entry-count
/// or oversized extensible-sector bombs without rejecting embedded EOCDs prematurely so a
/// failing non-sentinel outer EOCD still falls back to earlier candidates.
pub(super) fn probe_non_sentinel_zip64_locator<R: Read + Seek>(
    reader: &mut R,
    tail: &TailWindow<'_>,
    locator_pos: u64,
    loc: Zip64Locator,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    let _ = find_zip64_records_ending_at(reader, tail, locator_pos, max_entries)?;
    if let Some(raw) = read_fixed_56(reader, tail, loc.eocd64_offset)?
        && &raw[0..4] == ZIP64_EOCD_SIGNATURE
    {
        let rec = parse_zip64_record(&raw);
        let rec_decl = rec.disk_entries.max(rec.total_entries);
        if rec_decl > max_entries {
            return Err(ZipGuardError::TooManyEntries {
                count: rec_decl,
                max_entries,
            });
        }
        if loc.eocd64_offset < locator_pos
            && rec.record_size.checked_add(ZIP64_RECORD_OVERHEAD)
                == Some(locator_pos - loc.eocd64_offset)
            && !valid_zip64_record_size(rec.record_size, locator_pos - loc.eocd64_offset)
        {
            return Err(ZipGuardError::InvalidArchive);
        }
    }
    Ok(())
}

pub(super) fn inspect_zip64_locator<R: Read + Seek>(
    reader: &mut R,
    tail: &TailWindow<'_>,
    locator_pos: u64,
    loc: Zip64Locator,
    eocd: &Zip32Eocd,
    max_entries: u64,
) -> Result<CandidateCd, ZipGuardError> {
    // 1. Inspect every `PK\x06\x06` ending at `locator_pos` within the bounded record-size
    // window so `zip 9.9.0`'s fallback search can never land on an unchecked record.
    let ending = find_zip64_records_ending_at(reader, tail, locator_pos, max_entries)?;

    // 2. Also probe the exact offset named by the locator so an inflated count there is
    // still reported as `TooManyEntries` even when its length or placement is invalid.
    if let Some(raw) = read_fixed_56(reader, tail, loc.eocd64_offset)?
        && &raw[0..4] == ZIP64_EOCD_SIGNATURE
    {
        let rec = parse_zip64_record(&raw);
        let rec_decl = rec.disk_entries.max(rec.total_entries);
        if rec_decl > max_entries {
            return Err(ZipGuardError::TooManyEntries {
                count: rec_decl,
                max_entries,
            });
        }
    }

    // 3. Require the locator to point directly to the unique valid Zip64 EOCD ending right
    // at `locator_pos` with a bounded extensible data sector (refusing shifted/ambiguous
    // Zip64 records and oversized extensible sectors).
    if loc.total_disks > 1 || loc.eocd64_offset >= locator_pos {
        return Err(ZipGuardError::InvalidArchive);
    }
    let expected_len = locator_pos - loc.eocd64_offset;
    if !(ZIP64_EOCD_MIN_BYTES_U64..=ZIP64_EOCD_MAX_BYTES).contains(&expected_len) {
        return Err(ZipGuardError::InvalidArchive);
    }
    let [matched] = ending.as_slice() else {
        return Err(ZipGuardError::InvalidArchive);
    };
    let z64_offset = matched.offset;
    let z64 = matched.record;
    if z64_offset != loc.eocd64_offset
        || matched.has_embedded_eocd
        || !valid_zip64_record_size(z64.record_size, expected_len)
        || z64.disk_number != 0
        || z64.disk_with_cd != 0
        || z64.disk_with_cd != loc.disk_with_cd
        || (eocd.disk_number != 0 && eocd.disk_number != u16::MAX)
        || (eocd.disk_with_cd != 0 && eocd.disk_with_cd != u16::MAX)
    {
        return Err(ZipGuardError::InvalidArchive);
    }

    let mut max_decl = z64.disk_entries.max(z64.total_entries);
    if eocd.disk_entries != u16::MAX {
        max_decl = max_decl.max(u64::from(eocd.disk_entries));
    }
    if eocd.total_entries != u16::MAX {
        max_decl = max_decl.max(u64::from(eocd.total_entries));
    }
    if max_decl > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: max_decl,
            max_entries,
        });
    }
    if z64.disk_entries != z64.total_entries {
        return Err(ZipGuardError::InvalidArchive);
    }
    let Some(cd_end) = z64.cd_offset.checked_add(z64.cd_size) else {
        return Err(ZipGuardError::InvalidArchive);
    };
    let min_cd_end = z64
        .total_entries
        .checked_mul(CDFH_MIN_BYTES_U64)
        .and_then(|bytes| bytes.checked_add(z64.cd_offset));
    if cd_end > z64_offset || min_cd_end.is_none_or(|end| end > z64_offset) {
        return Err(ZipGuardError::InvalidArchive);
    }
    Ok(CandidateCd {
        declared: z64.total_entries,
        cd_start: z64.cd_offset,
        cd_size: z64.cd_size,
        cd_end_limit: z64_offset,
        abuts: cd_end == z64_offset,
    })
}

fn valid_zip64_record_size(record_size: u64, expected_len: u64) -> bool {
    record_size
        .checked_sub(ZIP64_RECORD_MIN_SIZE)
        .is_some_and(|ext| ext <= MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES)
        && record_size.checked_add(ZIP64_RECORD_OVERHEAD) == Some(expected_len)
}

fn find_zip64_records_ending_at<R: Read + Seek>(
    reader: &mut R,
    tail: &TailWindow<'_>,
    locator_pos: u64,
    max_entries: u64,
) -> Result<Vec<MatchedZip64Record>, ZipGuardError> {
    let win_start = locator_pos.saturating_sub(ZIP64_EOCD_MAX_BYTES);
    let win_len = usize::try_from(locator_pos - win_start).unwrap_or(0);
    if win_len < ZIP64_EOCD_MIN_BYTES {
        return Ok(Vec::new());
    }
    let owned;
    let slice: &[u8] = if win_start >= tail.start {
        let rel = usize::try_from(win_start - tail.start).unwrap_or(0);
        &tail.bytes[rel..rel + win_len]
    } else {
        reader.seek(SeekFrom::Start(win_start))?;
        let mut buf = vec![0_u8; win_len];
        reader.read_exact(&mut buf)?;
        owned = buf;
        &owned
    };

    let mut ending = Vec::new();
    for rel in memmem::find_iter(slice, ZIP64_EOCD_SIGNATURE) {
        let Some(hdr_end) = rel.checked_add(ZIP64_EOCD_MIN_BYTES) else {
            continue;
        };
        if hdr_end > slice.len() {
            continue;
        }
        let rec = parse_zip64_record(&slice[rel..hdr_end]);
        let abs = win_start + u64::try_from(rel).unwrap_or(u64::MAX);
        if rec.record_size.checked_add(ZIP64_RECORD_OVERHEAD) != Some(locator_pos - abs) {
            continue;
        }
        let decl = rec.disk_entries.max(rec.total_entries);
        if decl > max_entries {
            return Err(ZipGuardError::TooManyEntries {
                count: decl,
                max_entries,
            });
        }
        if !valid_zip64_record_size(rec.record_size, locator_pos - abs) {
            return Err(ZipGuardError::InvalidArchive);
        }
        let has_embedded_eocd = memmem::find(&slice[hdr_end..], EOCD_SIGNATURE).is_some();
        ending.push(MatchedZip64Record {
            offset: abs,
            record: rec,
            has_embedded_eocd,
        });
    }
    Ok(ending)
}

pub(super) fn inspect_zip32_candidate<R: Read + Seek>(
    reader: &mut R,
    eocd_abs: u64,
    eocd: &Zip32Eocd,
    max_entries: u64,
) -> Result<CandidateCd, ZipGuardError> {
    let max_decl = u64::from(eocd.disk_entries).max(u64::from(eocd.total_entries));
    if max_decl > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: max_decl,
            max_entries,
        });
    }
    if eocd.disk_number != 0 || eocd.disk_with_cd != 0 || eocd.disk_entries != eocd.total_entries {
        return Err(ZipGuardError::InvalidArchive);
    }
    let declared = u64::from(eocd.total_entries);
    let cd_offset = u64::from(eocd.cd_offset);
    let cd_size = u64::from(eocd.cd_size);

    if declared == 0 {
        if cd_offset > eocd_abs || cd_size != 0 {
            return Err(ZipGuardError::InvalidArchive);
        }
        return Ok(CandidateCd {
            declared: 0,
            cd_start: cd_offset,
            cd_size: 0,
            cd_end_limit: eocd_abs,
            abuts: cd_offset == eocd_abs,
        });
    }
    if cd_offset >= eocd_abs {
        return Err(ZipGuardError::InvalidArchive);
    }

    // Prefer the abutting CD start implied by `cd_size` (matching `zip 9.9.0`, supporting
    // prepended-junk archives), then fall back to the direct `cd_offset`.
    let abutting = eocd_abs
        .checked_sub(cd_size)
        .filter(|&start| start >= cd_offset);
    if let Some(start) = abutting
        && has_central_header_at(reader, start, eocd_abs)?
    {
        return Ok(CandidateCd {
            declared,
            cd_start: start,
            cd_size,
            cd_end_limit: eocd_abs,
            abuts: true,
        });
    }
    if cd_offset
        .checked_add(cd_size)
        .is_some_and(|end| end <= eocd_abs)
        && has_central_header_at(reader, cd_offset, eocd_abs)?
    {
        return Ok(CandidateCd {
            declared,
            cd_start: cd_offset,
            cd_size,
            cd_end_limit: eocd_abs,
            abuts: cd_offset + cd_size == eocd_abs,
        });
    }
    Err(ZipGuardError::InvalidArchive)
}

fn has_central_header_at<R: Read + Seek>(
    reader: &mut R,
    pos: u64,
    limit: u64,
) -> Result<bool, ZipGuardError> {
    if pos.checked_add(4).is_none_or(|end| end > limit) {
        return Ok(false);
    }
    reader.seek(SeekFrom::Start(pos))?;
    let mut sig = [0_u8; 4];
    reader.read_exact(&mut sig)?;
    Ok(&sig == CENTRAL_HEADER)
}

fn read_fixed_56<R: Read + Seek>(
    reader: &mut R,
    tail: &TailWindow<'_>,
    offset: u64,
) -> Result<Option<[u8; ZIP64_EOCD_MIN_BYTES]>, ZipGuardError> {
    let Some(end) = offset.checked_add(ZIP64_EOCD_MIN_BYTES_U64) else {
        return Ok(None);
    };
    if end > tail.file_len {
        return Ok(None);
    }
    let mut buf = [0_u8; ZIP64_EOCD_MIN_BYTES];
    if offset >= tail.start {
        let rel = usize::try_from(offset - tail.start).unwrap_or(0);
        buf.copy_from_slice(&tail.bytes[rel..rel + ZIP64_EOCD_MIN_BYTES]);
    } else {
        reader.seek(SeekFrom::Start(offset))?;
        reader.read_exact(&mut buf)?;
    }
    Ok(Some(buf))
}

pub(super) fn parse_zip32_eocd(b: &[u8]) -> Zip32Eocd {
    Zip32Eocd {
        disk_number: u16::from_le_bytes([b[4], b[5]]),
        disk_with_cd: u16::from_le_bytes([b[6], b[7]]),
        disk_entries: u16::from_le_bytes([b[8], b[9]]),
        total_entries: u16::from_le_bytes([b[10], b[11]]),
        cd_size: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        cd_offset: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
        comment_len: usize::from(u16::from_le_bytes([b[20], b[21]])),
    }
}

pub(super) fn parse_zip64_locator(b: &[u8]) -> Zip64Locator {
    Zip64Locator {
        disk_with_cd: u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        eocd64_offset: u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]),
        total_disks: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
    }
}

fn parse_zip64_record(b: &[u8]) -> Zip64Record {
    Zip64Record {
        record_size: u64::from_le_bytes([b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11]]),
        disk_number: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
        disk_with_cd: u32::from_le_bytes([b[20], b[21], b[22], b[23]]),
        disk_entries: u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]),
        total_entries: u64::from_le_bytes([b[32], b[33], b[34], b[35], b[36], b[37], b[38], b[39]]),
        cd_size: u64::from_le_bytes([b[40], b[41], b[42], b[43], b[44], b[45], b[46], b[47]]),
        cd_offset: u64::from_le_bytes([b[48], b[49], b[50], b[51], b[52], b[53], b[54], b[55]]),
    }
}
