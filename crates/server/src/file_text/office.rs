//! The office documents whose text the paper library keeps for search: `.docx`, `.hwpx`
//! and `.hwp`, told apart by their bytes and never by their names, so that a Hangul
//! document saved as `report.docx` is still read, and gated, as the Hangul one it is.
//!
//! Everything is bounded before it is read: the bytes taken in
//! ([`MAX_EXTRACT_INPUT_BYTES`]), the entries of an archive ([`MAX_ZIP_ENTRIES`]), how
//! far an XML part unpacks against its packed size ([`MAX_PART_RATIO`]), the bytes
//! unpacked in all ([`MAX_UNPACKED_BYTES`]) and the text kept ([`MAX_OFFICE_TEXT_BYTES`]).
//! The XML reader is a flat loop that expands no entity past the five XML predefines and
//! numeric references and never follows a document type, and the compound-file reader
//! refuses a sector chain that comes back on itself.

use std::io::{Cursor, Read, Seek};

use zip::ZipArchive;

use super::cfb::{CFB_SIGNATURE, Cfb};
use super::hwp;
use super::normalize::TextCollector;
use super::zip_docs::{self, MAX_ZIP_ENTRIES, ZipKind};
use super::{
    ExtractedText, MAX_EXTRACT_INPUT_BYTES, MAX_UNPACKED_BYTES, ZIP_EMPTY_ARCHIVE, ZIP_LOCAL_HEADER,
};

/// The most text of one office document the library keeps, in UTF-8 bytes of its NFC
/// form (1 MiB): a few hundred pages of prose, cut into passages.
pub const MAX_OFFICE_TEXT_BYTES: usize = 1024 * 1024;

/// How many times its packed size an XML part of an archive may say it unpacks to
/// before the archive is taken for a ZIP bomb and not read. Word and Hangul markup packs
/// about ten to forty times; a part of one repeated byte packs about a thousand.
pub const MAX_PART_RATIO: u64 = 200;

/// The unpacked size under which a part is not held to [`MAX_PART_RATIO`]: a small part
/// of repeated markup packs far, and costs nothing to read.
const RATIO_FLOOR_BYTES: u64 = 1024 * 1024;

/// An office format the library reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeFormat {
    /// OOXML `WordprocessingML`.
    Docx,
    /// Hangul OWPML (KS X 6101), a ZIP package.
    Hwpx,
    /// Hangul 5.0, an OLE2 compound file.
    Hwp,
}

impl OfficeFormat {
    /// Whether the format is Hangul's (`.hwp`, `.hwpx`), which an organization's plan
    /// gates by `can_use_hwp_rag`.
    #[must_use]
    pub const fn is_hangul(self) -> bool {
        matches!(self, Self::Hwpx | Self::Hwp)
    }
}

/// What the library makes of the bytes of an office document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfficeText {
    /// Its text in NFC, at most [`MAX_OFFICE_TEXT_BYTES`], and whether a bound cut it.
    Text(ExtractedText),
    /// It is locked (a password, a distribution copy, DRM): there is no text to read.
    Locked,
    /// It is larger than is read: more bytes than [`MAX_EXTRACT_INPUT_BYTES`], more
    /// entries than an archive is read with (4,096), or a part past [`MAX_PART_RATIO`].
    TooLarge,
}

/// The office format `bytes` hold, judged by their signature and their layout: a ZIP
/// with `word/document.xml` or an OWPML package, or a compound file whose `FileHeader`
/// begins as Hangul's does. `None` for anything else, a Word 97 file among them.
#[must_use]
pub fn sniff_office_format(bytes: &[u8]) -> Option<OfficeFormat> {
    if is_zip(bytes) {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return None;
        }
        let names = zip_docs::entry_names(&archive);
        return match zip_docs::zip_kind(&mut archive, &names)? {
            ZipKind::Docx => Some(OfficeFormat::Docx),
            ZipKind::Hwpx => Some(OfficeFormat::Hwpx),
        };
    }
    (bytes.get(..CFB_SIGNATURE.len()) == Some(CFB_SIGNATURE.as_slice()) && hwp::is_hwp_bytes(bytes))
        .then_some(OfficeFormat::Hwp)
}

/// The text of `bytes`, a document [`sniff_office_format`] found to be of `format`.
/// Corrupt or truncated bytes give what was read before the fault, or no text; they never
/// panic.
#[must_use]
pub fn extract_office_text(bytes: &[u8], format: OfficeFormat) -> OfficeText {
    if bytes.len() > MAX_EXTRACT_INPUT_BYTES {
        return OfficeText::TooLarge;
    }
    let mut budget = MAX_UNPACKED_BYTES;
    let mut out = TextCollector::with_limit(MAX_OFFICE_TEXT_BYTES);
    match format {
        OfficeFormat::Docx | OfficeFormat::Hwpx => {
            let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else {
                return OfficeText::Text(ExtractedText::EMPTY);
            };
            if archive.len() > MAX_ZIP_ENTRIES || has_bomb_part(&mut archive) {
                return OfficeText::TooLarge;
            }
            let names = zip_docs::entry_names(&archive);
            let Some(kind) = zip_docs::zip_kind(&mut archive, &names) else {
                return OfficeText::Text(ExtractedText::EMPTY);
            };
            zip_docs::extract_zip_kind(&mut archive, kind, &names, &mut budget, &mut out);
        }
        OfficeFormat::Hwp => {
            let Some(cfb) = Cfb::parse(bytes) else {
                return OfficeText::Text(ExtractedText::EMPTY);
            };
            if hwp::is_locked(&cfb) {
                return OfficeText::Locked;
            }
            hwp::extract_hwp(&cfb, &mut budget, &mut out);
        }
    }
    let mut text = out.finish();
    text.truncated |= budget == 0;
    OfficeText::Text(text)
}

fn is_zip(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some(head) if head == ZIP_LOCAL_HEADER || head == ZIP_EMPTY_ARCHIVE)
}

/// Whether an XML part of `archive` says it unpacks past [`MAX_PART_RATIO`] times its
/// packed size (and past [`RATIO_FLOOR_BYTES`]), read from its directory without
/// unpacking anything. A part that lies about its size is still held by the unpacked
/// budget of the extraction.
fn has_bomb_part<R: Read + Seek>(archive: &mut ZipArchive<R>) -> bool {
    (0..archive.len()).any(|index| {
        let Ok(entry) = archive.by_index_raw(index) else {
            return false;
        };
        // A name that is no UTF-8 is never read by name, so it is never a part read.
        let is_xml = entry.name().is_ok_and(|name| {
            std::path::Path::new(name.as_ref())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
        });
        let size = entry.size();
        is_xml
            && size > RATIO_FLOOR_BYTES
            && size > entry.compressed_size().saturating_mul(MAX_PART_RATIO)
    })
}

#[cfg(test)]
mod tests;
