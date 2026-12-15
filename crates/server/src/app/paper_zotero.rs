//! Bounded Zotero WebDAV `<KEY>.prop` XML and `<KEY>.zip` attachment archive parser.
//!
//! Decodes Zotero's `%ZB64` Base64-encoded entry names (before path splitting) and
//! delegates standard entries to Wave 24F's UTF-8 / CP949 / NFC decoder (`zip_name`),
//! skipping OS metadata junk (`__MACOSX/`, `._*`, `.DS_Store`, `Thumbs.db`, `desktop.ini`,
//! `.zotero*`) and refusing zip-slip, symlinks, oversized streams, high compression ratios,
//! and excessive entry counts.

use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use fvoci_model::paper::is_os_junk_filename;
use quick_xml::Reader;
use quick_xml::events::Event;
use unicode_normalization::UnicodeNormalization as _;
use zip::ZipArchive;

use crate::app::import::zip_name::{Head, Unmarked, entry_name};
use crate::file_text::zip_guard::{ZipGuardError, check_zip_entries_slice};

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

/// Counting reader wrapper tracking actual raw bytes consumed by the decompressor so
/// trailing-padded or header-spoofed ZIP entries cannot bypass [`MAX_ZOTERO_ZIP_RATIO`].
struct MeteredRead<R> {
    inner: R,
    bytes_read: Arc<AtomicU64>,
}

impl<R: Read> Read for MeteredRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.bytes_read
            .fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
        Ok(n)
    }
}

impl<R: Seek> Seek for MeteredRead<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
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
    check_zip_entries_slice(zip_bytes, MAX_ZOTERO_ZIP_ENTRIES).map_err(|err| match err {
        ZipGuardError::TooManyEntries { count, .. } => ZoteroZipError::TooManyEntries {
            count: usize::try_from(count).unwrap_or(usize::MAX),
        },
        ZipGuardError::EntryCountMismatch
        | ZipGuardError::InvalidArchive
        | ZipGuardError::Io(_) => ZoteroZipError::InvalidArchive(err.to_string()),
    })?;
    let raw_bytes_read = Arc::new(AtomicU64::new(0));
    let metered = MeteredRead {
        inner: Cursor::new(zip_bytes),
        bytes_read: Arc::clone(&raw_bytes_read),
    };
    let mut archive =
        ZipArchive::new(metered).map_err(|e| ZoteroZipError::InvalidArchive(e.to_string()))?;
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

    let zip_len = u64::try_from(zip_bytes.len()).unwrap_or(u64::MAX);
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
        let header_compressed = entry.compressed_size().min(zip_len);
        let raw_before = raw_bytes_read.load(Ordering::Relaxed);
        let remaining = MAX_ZOTERO_ZIP_UNPACKED_BYTES.saturating_sub(total_unpacked);
        let bytes = read_bounded_entry(
            &mut entry,
            remaining,
            header_compressed,
            &raw_bytes_read,
            raw_before,
        )?;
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
    reader: &mut impl Read,
    max_bytes: u64,
    header_compressed: u64,
    raw_bytes_read: &AtomicU64,
    raw_before: u64,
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
        if next_len >= RATIO_CHECK_FLOOR_BYTES {
            let actual_raw = raw_bytes_read
                .load(Ordering::Relaxed)
                .saturating_sub(raw_before);
            let effective_compressed = if actual_raw > 0 {
                header_compressed.min(actual_raw).max(1)
            } else {
                header_compressed.max(1)
            };
            if next_len > effective_compressed.saturating_mul(MAX_ZOTERO_ZIP_RATIO) {
                return Err(ZoteroZipError::ZipBomb);
            }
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

    /// Builds a valid single-entry DEFLATE ZIP whose compressed entry payload has
    /// `trailing_padding` junk bytes appended after the DEFLATE end-of-block marker,
    /// inflating `entry.compressed_size()` in both headers while `flate2` consumes only
    /// the short leading DEFLATE stream.
    fn build_trailing_padded_deflate_zip(
        name: &str,
        uncompressed: &[u8],
        trailing_padding: usize,
    ) -> Vec<u8> {
        use std::io::Write as _;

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
    fn zotero_trailing_padded_deflate_ratio_bomb_is_rejected_while_normal_pdf_passes() {
        // 4 MiB payload starting with `%PDF-1.7\n` compresses to ~4 KiB; padding it by
        // 64 KiB drops the header-declared ratio to ~60:1 (below 100:1), which only the
        // `MeteredRead` actual-raw-bytes counter catches as a >100:1 zip bomb.
        let mut bomb_pdf = b"%PDF-1.7\n".to_vec();
        bomb_pdf.resize(4 * 1024 * 1024, 0);
        let padded_zip = build_trailing_padded_deflate_zip("paper.pdf", &bomb_pdf, 64 * 1024);
        assert_eq!(
            extract_pdf_from_zotero_zip(&padded_zip).unwrap_err(),
            ZoteroZipError::ZipBomb,
            "trailing-padded DEFLATE bomb must be caught by MeteredRead"
        );

        // Normal valid PDF archive extracts cleanly.
        let valid_pdf = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n";
        let valid_zip = build_trailing_padded_deflate_zip("article.pdf", valid_pdf, 0);
        let extracted = extract_pdf_from_zotero_zip(&valid_zip).expect("valid Zotero PDF");
        assert_eq!(extracted.filename, "article.pdf");
        assert_eq!(extracted.bytes, valid_pdf);

        // Crafted Zip64 EOCD inflated entry count is rejected before ZipArchive::new.
        let zip64_bomb =
            crate::file_text::zip_guard::tests::build_crafted_zip64_inflated_eocd(500_000);
        assert_eq!(
            extract_pdf_from_zotero_zip(&zip64_bomb).unwrap_err(),
            ZoteroZipError::TooManyEntries { count: 500_000 },
            "Zotero parser must reject inflated Zip64 EOCD before ZipArchive::new"
        );
    }
}
