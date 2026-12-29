//! Hardened ZIP and raw-byte bundle reading for external imports (Trello JSON, Notion ZIP).
//!
//! Treats every uploaded byte as untrusted: rejects path traversal (`..`, absolute paths,
//! backslashes, drive prefixes, NUL/control characters), symlinks and special Unix modes,
//! encrypted entries, excessive path depth or component length, excessive entry counts,
//! single-entry and total decompressed byte ceilings, per-entry and global compression
//! ratio violations (defeating spoofed headers, overlapping entries, and nested ZIP
//! amplification), excessive nested ZIP counts/bytes/depth, and FD leaks from empty
//! nested archives. Untrusted archive entry paths never touch `Path::join`.

mod scan;

use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use unicode_normalization::UnicodeNormalization as _;

use super::archive::{Archive, open_import_file, zip_error};
use super::bundle_path::{has_drive_prefix, is_control_or_bidi};
use super::bundle_stream::{blocking_within, check_parse_deadline};
use super::summary::BundleLimits;
use crate::app::doomed::Doomed;
use crate::error::{AppError, Reason};

use scan::{check_compression_ratios, open_blocking};

/// Chunk size used during streaming decompression and bounded file reads.
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// An opened ZIP archive paired with its actual backing file byte length and raw-read
/// byte counter so compression ratios never trust spoofable ZIP header metadata.
#[derive(Debug, Clone)]
pub(super) struct OpenedArchive {
    archive: Archive,
    file_len: u64,
    bytes_read: Arc<AtomicU64>,
}

/// One validated file entry inside a [`SafeBundle`].
#[derive(Debug, Clone)]
pub(crate) struct BundleEntry {
    /// Normalized forward-slash relative path within the bundle.
    pub(crate) path: String,
    /// Index of the owning ZIP archive in [`SafeBundle::archives`].
    archive_index: usize,
    /// Index of the entry inside that ZIP archive.
    entry_index: usize,
    /// Verified uncompressed byte count measured while streaming.
    pub(crate) unpacked_bytes: u64,
}

impl BundleEntry {
    pub(super) const fn entry_index(&self) -> usize {
        self.entry_index
    }
}

/// A validated, read-only handle to a ZIP bundle and any safely unpacked nested ZIPs.
///
/// Temporary files holding nested ZIPs live under `_workdir` and are deleted on drop.
#[derive(Debug)]
pub(crate) struct SafeBundle {
    archives: Vec<OpenedArchive>,
    entries: Vec<BundleEntry>,
    limits: BundleLimits,
    /// The entries left out as what macOS adds beside the files, as they were written.
    skipped: Vec<String>,
    _workdir: Option<Doomed>,
}

/// Shared accounting budget across outer and nested ZIP archives.
#[derive(Debug, Default)]
pub(super) struct BundleBudget {
    entries: u64,
    total_unpacked: u64,
    outer_file_len: u64,
    nested_counter: usize,
    nested_zip_bytes: u64,
}

impl SafeBundle {
    /// Opens, scans, and validates a ZIP bundle at `path` off the async runtime.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid ZIPs, traversal, symlinks/special modes, encrypted entries,
    /// excessive path depth/name length, nested ZIP depth, or parse timeout; and 413 for
    /// entry count, nested ZIP count/size, entry/total byte, or compression ratio bounds.
    pub(crate) async fn open(
        path: &Path,
        temp_root: &Path,
        limits: BundleLimits,
    ) -> Result<Self, AppError> {
        let deadline = Instant::now() + limits.parse_timeout;
        let (path, temp_root) = (path.to_owned(), temp_root.to_owned());
        blocking_within(deadline, limits.parse_timeout, "bundle scan", move || {
            open_blocking(&path, &temp_root, limits, deadline)
        })
        .await?
    }

    pub(super) fn opened_archive(&self, entry: &BundleEntry) -> OpenedArchive {
        self.archives[entry.archive_index].clone()
    }

    pub(super) const fn limits(&self) -> BundleLimits {
        self.limits
    }

    /// All validated regular file entries in deterministic bundle order.
    #[must_use]
    pub(crate) fn entries(&self) -> &[BundleEntry] {
        &self.entries
    }

    /// The entries left out as what macOS adds beside the files (`__MACOSX/`, `.DS_Store`,
    /// an `AppleDouble` `._<name>`), as they were written, in bundle order.
    #[must_use]
    pub(crate) fn skipped(&self) -> &[String] {
        &self.skipped
    }

    /// Reads a text entry (`.md`, `.csv`, `.json`) into memory up to `limit` bytes.
    ///
    /// # Errors
    ///
    /// Returns 413 on byte/ratio bounds, and 400 on decompression, UTF-8, NUL, or timeout.
    #[cfg(test)]
    pub(crate) async fn read_text(
        &self,
        entry: &BundleEntry,
        limit: u64,
    ) -> Result<String, AppError> {
        let deadline = Instant::now() + self.limits.parse_timeout;
        self.read_text_before(entry, limit, deadline).await
    }

    /// Reads a text entry up to `limit` bytes, enforcing a shared `deadline`.
    pub(crate) async fn read_text_before(
        &self,
        entry: &BundleEntry,
        limit: u64,
        deadline: Instant,
    ) -> Result<String, AppError> {
        let mut opened = self.archives[entry.archive_index].clone();
        let entry_index = entry.entry_index;
        let limits = self.limits;
        blocking_within(deadline, limits.parse_timeout, "bundle read", move || {
            let mut bytes = Vec::new();
            let mut budget = BundleBudget::default();
            stream_decompress(
                &mut opened,
                entry_index,
                limit,
                &limits,
                Some(deadline),
                &mut budget,
                &mut bytes,
            )?;
            let text = String::from_utf8(bytes).map_err(|error| {
                AppError::bad_request(format_args!(
                    "archive text entry is not valid UTF-8: {error}"
                ))
            })?;
            if text.contains('\0') {
                return Err(AppError::bad_request(
                    "archive text entry contains U+0000 character",
                ));
            }
            Ok(text)
        })
        .await?
    }
}

/// Streaming decompression enforcing `Read::take`, per-entry and global byte budgets,
/// per-entry/global compression ratios, and `deadline` if any: scanning and parsing have
/// one, streaming a staged file into storage none (it goes at the storage's pace).
/// Never trusts ZIP size headers.
pub(super) fn stream_decompress(
    opened: &mut OpenedArchive,
    index: usize,
    entry_limit: u64,
    limits: &BundleLimits,
    deadline: Option<Instant>,
    budget: &mut BundleBudget,
    out: &mut impl io::Write,
) -> Result<u64, AppError> {
    let raw_before = opened.bytes_read.load(Ordering::Relaxed);
    let mut entry = opened
        .archive
        .by_index(index)
        .map_err(|error| zip_error(&error))?;
    let header_compressed = entry.compressed_size().min(opened.file_len);
    let mut limited = entry.by_ref().take(entry_limit.saturating_add(1));
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    let mut entry_read: u64 = 0;
    loop {
        deadline.map_or(Ok(()), |at| check_parse_deadline(at, limits.parse_timeout))?;
        let count = match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(AppError::bad_request(format_args!(
                    "cannot read archive entry: {error}"
                )));
            }
        };
        let count_u64 = u64::try_from(count).unwrap_or(u64::MAX);
        entry_read = entry_read.saturating_add(count_u64);
        if entry_read > entry_limit {
            return Err(AppError::too_large(
                format_args!("archive entry unpacks to more than {entry_limit} bytes"),
                entry_limit,
            )
            .with_reason(Reason::ArchiveEntryTooLarge));
        }
        budget.total_unpacked = budget.total_unpacked.saturating_add(count_u64);
        if budget.total_unpacked > limits.max_total_unpacked_bytes {
            return Err(AppError::too_large(
                format_args!(
                    "archive entries unpack to more than {} bytes",
                    limits.max_total_unpacked_bytes
                ),
                limits.max_total_unpacked_bytes,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        let raw_read = opened
            .bytes_read
            .load(Ordering::Relaxed)
            .saturating_sub(raw_before);
        check_compression_ratios(entry_read, header_compressed, raw_read, budget, limits)?;
        out.write_all(&buf[..count]).map_err(|error| {
            AppError::internal(format_args!("cannot write unpacked archive entry: {error}"))
        })?;
    }
    Ok(entry_read)
}

/// Reads a standalone file (such as Trello JSON) into memory up to `limit` bytes.
///
/// # Errors
///
/// Returns 413 (`Reason::ArchiveTooLarge`) if the file is larger than `limit`, or 500 on
/// I/O failure.
pub(crate) async fn read_bounded_file(path: &Path, limit: u64) -> Result<Vec<u8>, AppError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = open_import_file(&path, "cannot open import file")?;
        let mut out = Vec::new();
        let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
        let mut total: u64 = 0;
        loop {
            let read = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(AppError::internal(format_args!(
                        "cannot read import file: {error}"
                    )));
                }
            };
            total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if total > limit {
                return Err(AppError::too_large(
                    format_args!("import file is larger than {limit} bytes"),
                    limit,
                )
                .with_reason(Reason::ArchiveTooLarge));
            }
            out.extend_from_slice(&buf[..read]);
        }
        Ok(out)
    })
    .await
    .map_err(|error| AppError::internal(format_args!("import file read task failed: {error}")))?
}

/// Verifies that a JSON byte buffer contains neither raw U+0000 bytes nor `\u0000`
/// escapes and nests `{`/`[` at most `max_depth` levels deep, before handing it to
/// `serde_json`.
///
/// # Errors
///
/// Returns a 400 error if a NUL byte / `\u0000` escape is present or nesting exceeds `max_depth`.
pub(crate) fn check_json_safety(bytes: &[u8], max_depth: usize) -> Result<(), AppError> {
    if bytes.contains(&0) {
        return Err(AppError::bad_request(
            "JSON input contains forbidden U+0000 byte",
        ));
    }
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
                if byte == b'u' && bytes.get(idx + 1..idx + 5) == Some(b"0000") {
                    return Err(AppError::bad_request(
                        "JSON input contains forbidden \\u0000 escape",
                    ));
                }
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth = depth.saturating_add(1);
                if depth > max_depth {
                    return Err(AppError::bad_request(format_args!(
                        "JSON nesting depth exceeds {max_depth} levels"
                    )));
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Safely resolves a relative Markdown link or image target against `base_dir` within a
/// bundle, in NFC as the entries' paths are ([`entry_name`]). Returns `None` for external
/// URLs, absolute paths, drive prefixes, backslashes, NUL/control bytes, invalid
/// percent-encoding, or any `..` escaping above the bundle root.
#[must_use]
pub(crate) fn resolve_relative_bundle_path(base_dir: &str, raw_target: &str) -> Option<String> {
    let target = raw_target
        .trim()
        .split(['#', '?'])
        .next()
        .unwrap_or_default();
    if target.is_empty()
        || target.starts_with('/')
        || target.contains('\\')
        || has_drive_prefix(target)
        || has_url_scheme(target)
    {
        return None;
    }
    let decoded: String = percent_decode_utf8(target)?.nfc().collect();
    if decoded.is_empty()
        || decoded.starts_with('/')
        || decoded.contains('\\')
        || has_drive_prefix(&decoded)
        || decoded.chars().any(is_control_or_bidi)
    {
        return None;
    }

    let mut stack: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    };
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => {
                if has_drive_prefix(other) {
                    return None;
                }
                stack.push(other);
            }
        }
    }
    (!stack.is_empty()).then(|| stack.join("/"))
}

/// Percent-decodes a UTF-8 URI path component. Returns `None` on malformed escapes or
/// non-UTF-8 byte sequences.
pub(crate) fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            let hi = hex_nibble(*bytes.get(idx + 1)?)?;
            let lo = hex_nibble(*bytes.get(idx + 2)?)?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Whether `text` begins with a URI scheme (`^[A-Za-z][A-Za-z0-9+.-]*:`).
pub(crate) fn has_url_scheme(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
}
