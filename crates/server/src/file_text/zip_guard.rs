//! Pre-open ZIP entry-count and EOCD/Zip64 consistency guard.
//!
//! Runs before `zip::ZipArchive::new` so a spoofed EOCD or Zip64 EOCD `number_of_files`
//! cannot pre-allocate an oversized central-directory `IndexMap`, and an archive packed
//! with excess central-directory headers is refused before the zip crate parses them.

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use memchr::memmem;
use zip::ZipArchive;

/// Signature starting each ZIP central-directory file header (APPNOTE 4.3.12).
pub(crate) const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";

/// End of Central Directory signature (APPNOTE 4.3.16, 22 bytes + up to 65,535-byte comment).
const EOCD_SIGNATURE: &[u8; 4] = b"PK\x05\x06";

/// Zip64 End of Central Directory Locator signature (APPNOTE 4.3.15, 20 bytes).
const ZIP64_LOCATOR_SIGNATURE: &[u8; 4] = b"PK\x06\x07";

/// Zip64 End of Central Directory Record signature (APPNOTE 4.3.14, >= 56 bytes).
const ZIP64_EOCD_SIGNATURE: &[u8; 4] = b"PK\x06\x06";

/// Fixed size of a Zip32 EOCD record without its trailing comment.
const EOCD_MIN_BYTES: usize = 22;

/// Fixed size of a Zip64 EOCD locator immediately preceding the EOCD record.
const ZIP64_LOCATOR_BYTES: usize = 20;

/// Minimum size of a Zip64 EOCD record (signature through total-entries field and offset).
const ZIP64_EOCD_MIN_BYTES: usize = 56;

/// Maximum tail window scanned to locate the EOCD and optional 20-byte Zip64 locator.
const MAX_EOCD_TAIL_BYTES: u64 = 22 + 65_535 + 20;

/// Chunk size read at a time by [`count_central_headers`].
pub(crate) const SCAN_CHUNK_BYTES: usize = 1024 * 1024;

/// Minimum streaming scan buffer for [`check_zip_entries_reader`].
const MIN_READER_SCAN_BYTES: usize = 4 * 1024;

/// Why a ZIP archive failed the pre-open entry-count guard.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ZipGuardError {
    /// Central-directory headers or EOCD/Zip64 declared entry count exceeded `max_entries`.
    #[error("zip archive has more than {max_entries} entries ({count})")]
    TooManyEntries { count: u64, max_entries: u64 },
    /// EOCD/Zip64 declared more entries than `PK\x01\x02` headers exist in the archive.
    #[error("zip: central directory entry count mismatch")]
    EntryCountMismatch,
    /// Archive is truncated, missing a valid EOCD, or has a malformed Zip64 record.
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

/// Validates EOCD (and Zip64 EOCD if present) declared entry counts against `max_entries`
/// and `counted_headers` before `ZipArchive::new` runs.
pub(crate) fn check_declared_eocd_entries<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    counted_headers: u64,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    let min_u64 = u64::try_from(EOCD_MIN_BYTES).unwrap_or(22);
    if file_len < min_u64 {
        return Err(ZipGuardError::InvalidArchive);
    }
    let tail_len = usize::try_from(file_len.min(MAX_EOCD_TAIL_BYTES)).unwrap_or(0);
    let tail_start = file_len - u64::try_from(tail_len).unwrap_or(0);
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0_u8; tail_len];
    reader.read_exact(&mut tail)?;

    let eocd_pos = find_exact_eocd(&tail).ok_or(ZipGuardError::InvalidArchive)?;
    let declared = inspect_eocd_at(reader, &tail, tail_start, file_len, eocd_pos, max_entries)?;

    // Also guard against a decoy exact-EOF EOCD placed after a Zip64 EOCD that would
    // trigger fallback in the `zip` crate.
    check_earlier_zip64_eocds(reader, &tail[..eocd_pos], file_len, max_entries)?;

    if declared > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: declared,
            max_entries,
        });
    }
    if declared > counted_headers {
        return Err(ZipGuardError::EntryCountMismatch);
    }
    Ok(())
}

/// Pre-open guard for an in-memory ZIP byte slice, checking both `PK\x01\x02` header count
/// and EOCD/Zip64 declared entry counts against `max_entries`.
pub(crate) fn check_zip_entries_slice(
    bytes: &[u8],
    max_entries: usize,
) -> Result<(), ZipGuardError> {
    let max_u64 = u64::try_from(max_entries).unwrap_or(u64::MAX);
    let file_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if bytes.len() < EOCD_MIN_BYTES {
        return Err(ZipGuardError::InvalidArchive);
    }
    let mut counted = 0_u64;
    for _ in memmem::find_iter(bytes, CENTRAL_HEADER) {
        counted = counted.saturating_add(1);
        if counted > max_u64 {
            return Err(ZipGuardError::TooManyEntries {
                count: counted,
                max_entries: max_u64,
            });
        }
    }
    check_declared_eocd_entries(&mut Cursor::new(bytes), file_len, counted, max_u64)
}

/// Streaming pre-open guard for any seekable ZIP reader without loading the file into RAM.
/// Rewinds `reader` to offset 0 on success so it can be passed straight to `ZipArchive::new`.
pub(crate) fn check_zip_entries_reader<R: Read + Seek>(
    reader: &mut R,
    max_entries: usize,
) -> Result<(), ZipGuardError> {
    let max_u64 = u64::try_from(max_entries).unwrap_or(u64::MAX);
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len < u64::try_from(EOCD_MIN_BYTES).unwrap_or(22) {
        return Err(ZipGuardError::InvalidArchive);
    }
    reader.seek(SeekFrom::Start(0))?;
    let chunk_len = usize::try_from(file_len)
        .unwrap_or(SCAN_CHUNK_BYTES)
        .clamp(MIN_READER_SCAN_BYTES, SCAN_CHUNK_BYTES);
    let counted = count_central_headers_chunked(reader, max_u64, chunk_len)?;
    if counted > max_u64 {
        return Err(ZipGuardError::TooManyEntries {
            count: counted,
            max_entries: max_u64,
        });
    }
    check_declared_eocd_entries(reader, file_len, counted, max_u64)?;
    reader.seek(SeekFrom::Start(0))?;
    Ok(())
}

/// Validates an in-memory ZIP slice against `max_entries` before opening [`ZipArchive`].
pub(crate) fn open_zip_slice(
    bytes: &[u8],
    max_entries: usize,
) -> Result<ZipArchive<Cursor<&[u8]>>, ZipGuardError> {
    check_zip_entries_slice(bytes, max_entries)?;
    let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| ZipGuardError::InvalidArchive)?;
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
    let archive = ZipArchive::new(reader).map_err(|_| ZipGuardError::InvalidArchive)?;
    if archive.len() > max_entries {
        return Err(ZipGuardError::TooManyEntries {
            count: u64::try_from(archive.len()).unwrap_or(u64::MAX),
            max_entries: u64::try_from(max_entries).unwrap_or(u64::MAX),
        });
    }
    Ok(archive)
}

fn find_exact_eocd(tail: &[u8]) -> Option<usize> {
    (0..=tail.len().checked_sub(EOCD_MIN_BYTES)?)
        .rev()
        .find(|&pos| {
            &tail[pos..pos + 4] == EOCD_SIGNATURE && {
                let comment_len = usize::from(u16::from_le_bytes([tail[pos + 20], tail[pos + 21]]));
                pos + EOCD_MIN_BYTES + comment_len == tail.len()
            }
        })
}

fn inspect_eocd_at<R: Read + Seek>(
    reader: &mut R,
    tail: &[u8],
    tail_start: u64,
    file_len: u64,
    eocd_pos: usize,
    max_entries: u64,
) -> Result<u64, ZipGuardError> {
    let disk_16 = u16::from_le_bytes([tail[eocd_pos + 8], tail[eocd_pos + 9]]);
    let total_16 = u16::from_le_bytes([tail[eocd_pos + 10], tail[eocd_pos + 11]]);

    if eocd_pos >= ZIP64_LOCATOR_BYTES
        && &tail[eocd_pos - ZIP64_LOCATOR_BYTES..eocd_pos - 16] == ZIP64_LOCATOR_SIGNATURE
    {
        let loc = &tail[eocd_pos - ZIP64_LOCATOR_BYTES..eocd_pos];
        let z64_offset = u64::from_le_bytes([
            loc[8], loc[9], loc[10], loc[11], loc[12], loc[13], loc[14], loc[15],
        ]);
        let Some(z64_declared) = read_zip64_declared_entries(reader, z64_offset, file_len)? else {
            return Err(ZipGuardError::InvalidArchive);
        };
        let mut max_decl = z64_declared;
        if disk_16 != u16::MAX {
            max_decl = max_decl.max(u64::from(disk_16));
        }
        if total_16 != u16::MAX {
            max_decl = max_decl.max(u64::from(total_16));
        }
        return Ok(max_decl);
    }

    let declared = u64::from(disk_16).max(u64::from(total_16));
    if declared > max_entries {
        return Ok(declared);
    }
    let cd_offset = u64::from(u32::from_le_bytes([
        tail[eocd_pos + 16],
        tail[eocd_pos + 17],
        tail[eocd_pos + 18],
        tail[eocd_pos + 19],
    ]));
    let eocd_abs = tail_start.saturating_add(u64::try_from(eocd_pos).unwrap_or(u64::MAX));
    if cd_offset > eocd_abs || (declared > 0 && cd_offset == eocd_abs) {
        return Err(ZipGuardError::InvalidArchive);
    }
    Ok(declared)
}

fn check_earlier_zip64_eocds<R: Read + Seek>(
    reader: &mut R,
    prefix: &[u8],
    file_len: u64,
    max_entries: u64,
) -> Result<(), ZipGuardError> {
    if prefix.len() < ZIP64_LOCATOR_BYTES + 4 {
        return Ok(());
    }
    for pos in memmem::find_iter(prefix, EOCD_SIGNATURE) {
        if pos < ZIP64_LOCATOR_BYTES {
            continue;
        }
        let loc_start = pos - ZIP64_LOCATOR_BYTES;
        if &prefix[loc_start..loc_start + 4] != ZIP64_LOCATOR_SIGNATURE {
            continue;
        }
        let loc = &prefix[loc_start..pos];
        let z64_offset = u64::from_le_bytes([
            loc[8], loc[9], loc[10], loc[11], loc[12], loc[13], loc[14], loc[15],
        ]);
        if let Some(declared) = read_zip64_declared_entries(reader, z64_offset, file_len)?
            && declared > max_entries
        {
            return Err(ZipGuardError::TooManyEntries {
                count: declared,
                max_entries,
            });
        }
    }
    Ok(())
}

/// Reads the Zip64 EOCD record at `z64_offset`, returning `Ok(None)` if out of bounds or
/// missing the `PK\x06\x06` signature, or `Ok(Some(max(disk_64, total_64)))` when valid.
fn read_zip64_declared_entries<R: Read + Seek>(
    reader: &mut R,
    z64_offset: u64,
    file_len: u64,
) -> Result<Option<u64>, ZipGuardError> {
    let min_u64 = u64::try_from(ZIP64_EOCD_MIN_BYTES).unwrap_or(56);
    if z64_offset
        .checked_add(min_u64)
        .is_none_or(|end| end > file_len)
    {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(z64_offset))?;
    let mut z64 = [0_u8; ZIP64_EOCD_MIN_BYTES];
    reader.read_exact(&mut z64)?;
    if &z64[0..4] != ZIP64_EOCD_SIGNATURE {
        return Ok(None);
    }
    let disk_64 = u64::from_le_bytes([
        z64[24], z64[25], z64[26], z64[27], z64[28], z64[29], z64[30], z64[31],
    ]);
    let total_64 = u64::from_le_bytes([
        z64[32], z64[33], z64[34], z64[35], z64[36], z64[37], z64[38], z64[39],
    ]);
    Ok(Some(disk_64.max(total_64)))
}

#[cfg(test)]
pub(crate) mod tests;
