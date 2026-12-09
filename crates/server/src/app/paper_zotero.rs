//! Bounded Zotero WebDAV `<KEY>.prop` XML and `<KEY>.zip` attachment archive parser.
//!
//! Decodes Zotero's `%ZB64` Base64-encoded entry names (before path splitting) and
//! delegates standard entries to Wave 24F's UTF-8 / CP949 / NFC decoder (`zip_name`),
//! skipping OS metadata junk (`__MACOSX/`, `._*`, `.DS_Store`, `Thumbs.db`, `desktop.ini`,
//! `.zotero*`) and refusing zip-slip, symlinks, oversized streams, high compression ratios,
//! and excessive entry counts.

use std::io::{Cursor, Read as _};

use base64::Engine as _;
use fvoci_model::paper::is_os_junk_filename;
use quick_xml::Reader;
use quick_xml::events::Event;
use unicode_normalization::UnicodeNormalization as _;
use zip::ZipArchive;

use crate::app::import::zip_name::{Head, Unmarked, entry_name};

/// Maximum byte size of a Zotero `<KEY>.prop` XML sidecar (64 KiB).
pub(crate) const MAX_ZOTERO_PROP_BYTES: usize = 64 * 1024;

/// Maximum entry count inspected inside a Zotero `<KEY>.zip` archive.
pub(crate) const MAX_ZOTERO_ZIP_ENTRIES: usize = 64;

/// Maximum cumulative uncompressed bytes read from a Zotero `<KEY>.zip` archive (128 MiB).
pub(crate) const MAX_ZOTERO_ZIP_UNPACKED_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum uncompressed-to-compressed ratio allowed for entries larger than 64 KiB.
pub(crate) const MAX_ZOTERO_ZIP_RATIO: u64 = 100;

/// Minimum uncompressed size before enforcing compression-ratio zip-bomb detection.
const RATIO_CHECK_FLOOR_BYTES: u64 = 64 * 1024;

/// Zotero filename Base64 suffix per Zotero WebDAV storage spec.
const ZOTERO_B64_SUFFIX: &str = "%ZB64";

/// Parsed Zotero `<KEY>.prop` metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZoteroProp {
    /// Client modification time in milliseconds, if present and valid.
    pub(crate) mtime_ms: Option<i64>,
    /// Content hash recorded by Zotero, if present.
    pub(crate) hash: Option<String>,
}

/// Primary PDF attachment extracted from a Zotero `<KEY>.zip` archive.
#[derive(Debug, Clone)]
pub(crate) struct ExtractedZoteroPdf {
    /// Clean NFC basename of the PDF inside the archive.
    pub(crate) filename: String,
    /// Raw PDF bytes (starts with `%PDF-`).
    pub(crate) bytes: Vec<u8>,
}

/// Why a Zotero `<KEY>.zip` archive was refused or yielded no PDF.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ZoteroZipError {
    /// Archive structure is invalid or unreadable.
    #[error("invalid zip archive: {0}")]
    InvalidArchive(String),
    /// Archive exceeds [`MAX_ZOTERO_ZIP_ENTRIES`].
    #[error("zip archive has too many entries ({count} > {MAX_ZOTERO_ZIP_ENTRIES})")]
    TooManyEntries { count: usize },
    /// Archive contains a symlink entry (`S_IFLNK`).
    #[error("zip archive contains a symlink entry")]
    Symlink,
    /// Archive contains a path-traversal or illegal entry name.
    #[error("zip archive contains unsafe entry path")]
    ZipSlip,
    /// Entry or archive exceeds byte or compression-ratio ceilings.
    #[error("zip archive exceeded decompression safety limit")]
    ZipBomb,
    /// Archive parsed cleanly but contained no PDF entry.
    #[error("zip archive contains no PDF attachment")]
    NoPdfFound,
}

/// Parses a Zotero `<KEY>.prop` XML sidecar using `quick-xml` (bounded to 64 KiB, no regex).
#[must_use]
pub(crate) fn parse_zotero_prop(xml: &[u8]) -> Option<ZoteroProp> {
    if xml.is_empty() || xml.len() > MAX_ZOTERO_PROP_BYTES {
        return None;
    }
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::with_capacity(256);
    let mut current_tag: Option<Vec<u8>> = None;
    let mut mtime_ms = None;
    let mut hash = None;
    let mut depth = 0_usize;
    let mut events = 0_usize;
    loop {
        events += 1;
        if events > 1024 {
            return None;
        }
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > 8 {
                    return None;
                }
                current_tag = Some(e.name().as_ref().to_vec());
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                current_tag = None;
            }
            Ok(Event::Text(t)) => {
                let Ok(text) = t.decode() else { continue };
                match current_tag.as_deref() {
                    Some(b"mtime") => mtime_ms = text.trim().parse::<i64>().ok(),
                    Some(b"hash") => {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() && trimmed.len() <= 128 {
                            hash = Some(trimmed.to_owned());
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    Some(ZoteroProp { mtime_ms, hash })
}

/// Decodes one ZIP entry name: first handles Zotero's `%ZB64` Base64 encoding (before path
/// splitting because standard Base64 may contain `/`), otherwise uses Wave 24F's UTF-8 /
/// CP949 / NFC decoder, then validates against traversal, control, and bidi characters.
pub(crate) fn decode_zotero_entry_name(
    raw: &[u8],
    flags: u16,
    unmarked: Unmarked,
) -> Result<String, ZoteroZipError> {
    let decoded = if let Ok(ascii) = std::str::from_utf8(raw)
        && let Some(b64) = ascii.strip_suffix(ZOTERO_B64_SUFFIX)
    {
        decode_zb64(b64)?
    } else {
        entry_name(raw, flags, unmarked)
            .map_err(|_| ZoteroZipError::ZipSlip)?
            .path
    };
    validate_safe_entry_path(&decoded)?;
    Ok(decoded)
}

fn decode_zb64(encoded: &str) -> Result<String, ZoteroZipError> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(ZoteroZipError::ZipSlip);
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(trimmed))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed))
        .map_err(|_| ZoteroZipError::ZipSlip)?;
    let utf8 = String::from_utf8(raw).map_err(|_| ZoteroZipError::ZipSlip)?;
    Ok(utf8.nfc().collect())
}

fn validate_safe_entry_path(path: &str) -> Result<(), ZoteroZipError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path.chars().any(fvoci_model::is_invisible_or_control)
    {
        return Err(ZoteroZipError::ZipSlip);
    }
    for seg in path.split('/') {
        if seg == ".."
            || (seg.len() >= 2
                && seg.as_bytes()[0].is_ascii_alphabetic()
                && seg.as_bytes()[1] == b':')
        {
            return Err(ZoteroZipError::ZipSlip);
        }
    }
    Ok(())
}

fn is_zotero_or_os_junk(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    is_os_junk_filename(path) || base.starts_with(".zotero")
}

/// Extracts the primary PDF attachment from a Zotero `<KEY>.zip` byte buffer under strict
/// entry-count, symlink, zip-slip, `Read::take`, and compression-ratio bounds.
///
/// # Errors
///
/// Returns [`ZoteroZipError`] for hostile/malformed archives or archives without a PDF.
pub(crate) fn extract_pdf_from_zotero_zip(
    zip_bytes: &[u8],
) -> Result<ExtractedZoteroPdf, ZoteroZipError> {
    let cursor = Cursor::new(zip_bytes);
    let mut archive =
        ZipArchive::new(cursor).map_err(|e| ZoteroZipError::InvalidArchive(e.to_string()))?;
    if archive.len() > MAX_ZOTERO_ZIP_ENTRIES {
        return Err(ZoteroZipError::TooManyEntries {
            count: archive.len(),
        });
    }
    let raw_names: Vec<Vec<u8>> = (0..archive.len())
        .map(|i| {
            archive
                .by_index_raw(i)
                .map(|f| f.name_raw().to_vec())
                .map_err(|e| ZoteroZipError::InvalidArchive(e.to_string()))
        })
        .collect::<Result<_, _>>()?;
    let unmarked = Unmarked::of(raw_names.iter().map(Vec::as_slice));

    let mut total_unpacked = 0_u64;
    let mut found_pdf: Option<ExtractedZoteroPdf> = None;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| ZoteroZipError::InvalidArchive(e.to_string()))?;
        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o17_0000) == 0o12_0000)
        {
            return Err(ZoteroZipError::Symlink);
        }
        let flags = entry.flags().as_u16();
        let path = decode_zotero_entry_name(entry.name_raw(), flags, unmarked)?;
        if entry.is_dir() || is_zotero_or_os_junk(&path) {
            continue;
        }
        let compressed = entry.compressed_size().max(1);
        let remaining = MAX_ZOTERO_ZIP_UNPACKED_BYTES.saturating_sub(total_unpacked);
        let bytes = read_bounded_entry(&mut entry, remaining, compressed)?;
        total_unpacked = total_unpacked.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));

        let mut head = Head::default();
        let _ = std::io::Write::write(&mut head, &bytes);
        if head.is_apple_double() {
            continue;
        }
        let base = path.rsplit('/').next().unwrap_or(&path);
        let is_pdf =
            crate::file_text::is_pdf_prefix(&bytes) || base.to_ascii_lowercase().ends_with(".pdf");
        if is_pdf && crate::file_text::is_pdf_prefix(&bytes) && found_pdf.is_none() {
            found_pdf = Some(ExtractedZoteroPdf {
                filename: base.to_owned(),
                bytes,
            });
        }
    }
    found_pdf.ok_or(ZoteroZipError::NoPdfFound)
}

fn read_bounded_entry(
    reader: &mut impl std::io::Read,
    max_bytes: u64,
    compressed_size: u64,
) -> Result<Vec<u8>, ZoteroZipError> {
    let mut out = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    let mut limited = reader.take(max_bytes.saturating_add(1));
    loop {
        let n = limited
            .read(&mut chunk)
            .map_err(|e| ZoteroZipError::InvalidArchive(e.to_string()))?;
        if n == 0 {
            break;
        }
        let next_len = u64::try_from(out.len().saturating_add(n)).unwrap_or(u64::MAX);
        if next_len > max_bytes {
            return Err(ZoteroZipError::ZipBomb);
        }
        if next_len >= RATIO_CHECK_FLOOR_BYTES && next_len / compressed_size > MAX_ZOTERO_ZIP_RATIO
        {
            return Err(ZoteroZipError::ZipBomb);
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let xml = br#"<properties version="1"><mtime>1733500000000</mtime><hash>abc123</hash></properties>"#;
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
}
