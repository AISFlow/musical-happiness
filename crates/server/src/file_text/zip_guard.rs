//! Pre-open ZIP entry-count, Zip64 extensible-sector, and central-directory guard.
//!
//! Runs before `zip::ZipArchive::new` so a spoofed EOCD or Zip64 EOCD `number_of_files`
//! cannot pre-allocate an oversized central-directory `IndexMap`, a huge Zip64 extensible
//! data sector cannot exhaust RAM, decoy/shifted EOCD or Zip64 records cannot trigger
//! unchecked fallbacks in `zip`, and actual central-directory headers are walked directly
//! instead of scanning entry payload bytes for `PK\x01\x02`.

mod records;

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use memchr::memmem;
use zip::ZipArchive;

use self::records::{
    CandidateCd, EOCD_MIN_BYTES, EOCD_SEARCH_WINDOW_BYTES, EOCD_SIGNATURE, MAX_EOCD_TAIL_BYTES,
    TailWindow, ZIP64_LOCATOR_BYTES, ZIP64_LOCATOR_SIGNATURE, Zip32Eocd, inspect_zip32_candidate,
    inspect_zip64_locator, may_be_zip64, parse_zip32_eocd, parse_zip64_locator,
    probe_non_sentinel_zip64_locator,
};

/// Signature starting each ZIP central-directory file header (APPNOTE 4.3.12).
pub(crate) const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";

/// Fixed size of a central-directory file header before its variable-length fields.
pub(super) const CDFH_MIN_BYTES: usize = 46;
pub(super) const CDFH_MIN_BYTES_U64: u64 = 46;

/// Maximum Zip64 extensible data sector allowed before opening (64 KiB).
pub(crate) const MAX_ZIP64_EXTENSIBLE_SECTOR_BYTES: u64 = 64 * 1024;

/// Chunk size read at a time by [`count_central_headers`].
pub(crate) const SCAN_CHUNK_BYTES: usize = 1024 * 1024;

/// Why a ZIP archive failed the pre-open guard.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ZipGuardError {
    /// Central-directory headers or EOCD/Zip64 declared entry count exceeded `max_entries`.
    #[error("zip archive has more than {max_entries} entries ({count})")]
    TooManyEntries { count: u64, max_entries: u64 },
    /// EOCD/Zip64 declared entry count disagreed with the central-directory header walk.
    #[error("zip: central directory entry count mismatch")]
    EntryCountMismatch,
    /// Archive is truncated, missing a valid EOCD, or has a malformed/ambiguous Zip64 record.
    #[error("zip: invalid archive")]
    InvalidArchive,
    /// Underlying reader failed while seeking or reading.
    #[error("zip: archive read error: {0}")]
    Io(#[from] io::Error),
}

impl ZipGuardError {
    /// Whether this refusal was specifically caused by exceeding the entry-count ceiling.
    #[must_use]
    pub(crate) const fn is_too_many_entries(&self) -> bool {
        matches!(self, Self::TooManyEntries { .. })
    }
}

/// Counts `PK\x01\x02` central-header signatures streamed from `reader`, stopping on the
/// first chunk whose cumulative count exceeds `limit`.
pub(crate) fn count_central_headers(reader: &mut impl Read, limit: u64) -> io::Result<u64> {
    count_central_headers_chunked(reader, limit, SCAN_CHUNK_BYTES)
}

fn count_central_headers_chunked(
    reader: &mut impl Read,
    limit: u64,
    chunk_bytes: usize,
) -> io::Result<u64> {
    let mut chunk = vec![0_u8; chunk_bytes.max(CENTRAL_HEADER.len())];
    // Carry the trailing 3 bytes across reads so a signature spanning chunks is counted once.
    let mut carried = 0_usize;
    let mut count = 0_u64;
    let finder = memmem::Finder::new(CENTRAL_HEADER);
    loop {
        let read = match reader.read(chunk.get_mut(carried..).unwrap_or_default()) {
            Ok(0) => return Ok(count),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let filled = chunk.get(..carried + read).unwrap_or_default();
        let found = finder.find_iter(filled).count();
        count = count.saturating_add(u64::try_from(found).unwrap_or(u64::MAX));
        if count > limit {
            return Ok(count);
        }
        // Keep at most 3 bytes; 4 bytes would recount a signature at the end of `filled`.
        let keep = filled.len().min(CENTRAL_HEADER.len() - 1);
        let start = filled.len() - keep;
        chunk.copy_within(start..start + keep, 0);
        carried = keep;
    }
}

/// Validates EOCD, Zip64 EOCD/extensible-sector bounds, and central-directory headers
/// against `max_entries` before `ZipArchive::new` runs.
pub(crate) fn check_declared_eocd_entries<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    validate_zip_structure(reader, file_len, max_entries)
}

/// Pre-open guard for an in-memory ZIP byte slice, checking EOCD/Zip64 bounds and walking
/// actual central-directory headers against `max_entries`.
pub(crate) fn check_zip_entries_slice(
    bytes: &[u8],
    max_entries: usize,
) -> Result<(), ZipGuardError> {
    let max_u64 = u64::try_from(max_entries).unwrap_or(u64::MAX);
    let file_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    validate_zip_structure(&mut Cursor::new(bytes), file_len, max_u64)
}

/// Streaming pre-open guard for any seekable ZIP reader without loading the file into RAM.
/// Rewinds `reader` to offset 0 on success so it can be passed straight to `ZipArchive::new`.
pub(crate) fn check_zip_entries_reader<R: Read + Seek>(
    reader: &mut R,
    max_entries: usize,
) -> Result<(), ZipGuardError> {
    let max_u64 = u64::try_from(max_entries).unwrap_or(u64::MAX);
    let file_len = reader.seek(SeekFrom::End(0))?;
    validate_zip_structure(reader, file_len, max_u64)?;
    reader.seek(SeekFrom::Start(0))?;
    Ok(())
}

/// Validates an in-memory ZIP slice against `max_entries` before opening [`ZipArchive`].
pub(crate) fn open_zip_slice(
    bytes: &[u8],
    max_entries: usize,
) -> Result<ZipArchive<Cursor<&[u8]>>, ZipGuardError> {
    check_zip_entries_slice(bytes, max_entries)?;
    let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| {
        tracing::debug!(%error, "zip archive open failed after preflight");
        ZipGuardError::InvalidArchive
    })?;
    if archive.len() > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: u64::try_from(archive.len()).unwrap_or(u64::MAX),
            max_entries: u64::try_from(max_entries).unwrap_or(u64::MAX),
        });
    }
    Ok(archive)
}

/// Validates a seekable ZIP reader against `max_entries` before opening [`ZipArchive`].
pub(crate) fn open_zip_reader<R: Read + Seek>(
    mut reader: R,
    max_entries: usize,
) -> Result<ZipArchive<R>, ZipGuardError> {
    check_zip_entries_reader(&mut reader, max_entries)?;
    let archive = ZipArchive::new(reader).map_err(|error| {
        tracing::debug!(%error, "zip archive open failed after preflight");
        ZipGuardError::InvalidArchive
    })?;
    if archive.len() > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: u64::try_from(archive.len()).unwrap_or(u64::MAX),
            max_entries: u64::try_from(max_entries).unwrap_or(u64::MAX),
        });
    }
    Ok(archive)
}

struct EocdAt {
    pos: usize,
    abs: u64,
    comment_end: usize,
    eocd: Zip32Eocd,
}

enum CandidateOutcome {
    /// Matches `zip 9.9.0`'s non-fallback acceptance (`central_directory_abuts_end()`), so
    /// `ZipArchive::new` cannot fall back past this record to an earlier EOCD.
    AcceptedAbutting,
    /// Valid but non-abutting record: continue scanning earlier EOCDs in case `zip 9.9.0`
    /// fails central-header decoding here and falls back.
    AcceptedNonAbutting,
    /// Non-fatal candidate mismatch; record and keep scanning backwards as `zip 9.9.0` does.
    Rejected(ZipGuardError),
}

fn validate_zip_structure<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    let min_u64 = u64::try_from(EOCD_MIN_BYTES).unwrap_or(22);
    if file_len < min_u64 {
        return Err(ZipGuardError::InvalidArchive);
    }
    let tail_len = usize::try_from(file_len.min(MAX_EOCD_TAIL_BYTES)).unwrap_or(0);
    let tail_start = file_len - u64::try_from(tail_len).unwrap_or(0);
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail_buf = vec![0_u8; tail_len];
    reader.read_exact(&mut tail_buf)?;
    let tail = TailWindow {
        bytes: &tail_buf,
        start: tail_start,
        file_len,
    };

    let min_eocd_abs = file_len.saturating_sub(EOCD_SEARCH_WINDOW_BYTES);
    let Some(max_pos) = tail.bytes.len().checked_sub(EOCD_MIN_BYTES) else {
        return Err(ZipGuardError::InvalidArchive);
    };

    let mut found_valid = false;
    let mut first_err: Option<ZipGuardError> = None;

    for pos in (0..=max_pos).rev() {
        if &tail.bytes[pos..pos + 4] != EOCD_SIGNATURE {
            continue;
        }
        let eocd_abs = tail.start + u64::try_from(pos).unwrap_or(u64::MAX);
        if eocd_abs < min_eocd_abs {
            break;
        }
        let eocd = parse_zip32_eocd(&tail.bytes[pos..pos + EOCD_MIN_BYTES]);
        let Some(comment_end) = pos
            .checked_add(EOCD_MIN_BYTES)
            .and_then(|s| s.checked_add(eocd.comment_len))
        else {
            continue;
        };
        if comment_end > tail.bytes.len() {
            continue;
        }
        let at = EocdAt {
            pos,
            abs: eocd_abs,
            comment_end,
            eocd,
        };
        match inspect_eocd_candidate(reader, &tail, &at, max_entries)? {
            CandidateOutcome::AcceptedAbutting => return Ok(()),
            CandidateOutcome::AcceptedNonAbutting => found_valid = true,
            CandidateOutcome::Rejected(err) => first_err = first_err.or(Some(err)),
        }
    }

    if found_valid {
        Ok(())
    } else {
        Err(first_err.unwrap_or(ZipGuardError::InvalidArchive))
    }
}

fn inspect_eocd_candidate<R: Read + Seek>(
    reader: &mut R,
    tail: &TailWindow<'_>,
    at: &EocdAt,
    max_entries: u64,
) -> Result<CandidateOutcome, ZipGuardError> {
    // Refuse EOCD signatures embedded inside another EOCD's comment (checked after any
    // later candidate so an inflated decoy inside the comment reports TooManyEntries).
    if memmem::find(
        &tail.bytes[at.pos + EOCD_MIN_BYTES..at.comment_end],
        EOCD_SIGNATURE,
    )
    .is_some()
    {
        return Err(ZipGuardError::InvalidArchive);
    }

    let has_locator = at.pos >= ZIP64_LOCATOR_BYTES
        && &tail.bytes[at.pos - ZIP64_LOCATOR_BYTES..at.pos - 16] == ZIP64_LOCATOR_SIGNATURE;
    let uses_zip64 = has_locator && may_be_zip64(&at.eocd);

    let candidate = if uses_zip64 {
        let loc = parse_zip64_locator(&tail.bytes[at.pos - ZIP64_LOCATOR_BYTES..at.pos]);
        let locator_pos = at.abs - u64::try_from(ZIP64_LOCATOR_BYTES).unwrap_or(20);
        inspect_zip64_locator(reader, tail, locator_pos, loc, &at.eocd, max_entries)?
    } else {
        if has_locator {
            let loc = parse_zip64_locator(&tail.bytes[at.pos - ZIP64_LOCATOR_BYTES..at.pos]);
            let locator_pos = at.abs - u64::try_from(ZIP64_LOCATOR_BYTES).unwrap_or(20);
            probe_non_sentinel_zip64_locator(reader, tail, locator_pos, loc, max_entries)?;
        }
        match inspect_zip32_candidate(reader, at.abs, &at.eocd, max_entries) {
            Ok(cand) => cand,
            Err(err @ (ZipGuardError::TooManyEntries { .. } | ZipGuardError::Io(_))) => {
                return Err(err);
            }
            Err(err) => return Ok(CandidateOutcome::Rejected(err)),
        }
    };

    match walk_central_directory(reader, candidate, max_entries) {
        Ok(()) if candidate.abuts => Ok(CandidateOutcome::AcceptedAbutting),
        Ok(()) => Ok(CandidateOutcome::AcceptedNonAbutting),
        Err(err @ (ZipGuardError::TooManyEntries { .. } | ZipGuardError::Io(_))) => Err(err),
        Err(err) if uses_zip64 => Err(err),
        Err(err) => Ok(CandidateOutcome::Rejected(err)),
    }
}

fn walk_central_directory<R: Read + Seek>(
    reader: &mut R,
    cand: CandidateCd,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    if cand.declared > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: cand.declared,
            max_entries,
        });
    }
    let cd_end = cand
        .cd_start
        .checked_add(cand.cd_size)
        .filter(|&end| end <= cand.cd_end_limit)
        .ok_or(ZipGuardError::InvalidArchive)?;
    if cand.declared == 0 {
        return if cand.cd_size == 0 {
            Ok(())
        } else {
            Err(ZipGuardError::EntryCountMismatch)
        };
    }
    let min_bytes = cand
        .declared
        .checked_mul(CDFH_MIN_BYTES_U64)
        .ok_or(ZipGuardError::InvalidArchive)?;
    if cand.cd_size < min_bytes {
        return Err(ZipGuardError::EntryCountMismatch);
    }

    reader.seek(SeekFrom::Start(cand.cd_start))?;
    let mut pos = cand.cd_start;
    let mut count = 0_u64;
    let mut hdr = [0_u8; CDFH_MIN_BYTES];
    while pos < cd_end {
        if cd_end - pos < CDFH_MIN_BYTES_U64 {
            return Err(ZipGuardError::InvalidArchive);
        }
        reader.read_exact(&mut hdr)?;
        if &hdr[0..4] != CENTRAL_HEADER {
            return Err(ZipGuardError::InvalidArchive);
        }
        count = count.saturating_add(1);
        if count > max_entries {
            return Err(ZipGuardError::TooManyEntries { count, max_entries });
        }
        let name_len = u64::from(u16::from_le_bytes([hdr[28], hdr[29]]));
        let extra_len = u64::from(u16::from_le_bytes([hdr[30], hdr[31]]));
        let comment_len = u64::from(u16::from_le_bytes([hdr[32], hdr[33]]));
        let skip = name_len + extra_len + comment_len;
        let next = pos
            .checked_add(CDFH_MIN_BYTES_U64)
            .and_then(|p| p.checked_add(skip))
            .ok_or(ZipGuardError::InvalidArchive)?;
        if next > cd_end {
            return Err(ZipGuardError::InvalidArchive);
        }
        if skip > 0 {
            reader.seek(SeekFrom::Start(next))?;
        }
        pos = next;
    }
    if count != cand.declared {
        return Err(ZipGuardError::EntryCountMismatch);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
