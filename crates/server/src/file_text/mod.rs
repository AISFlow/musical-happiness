//! Pure-Rust bounded plain-text extractor for document attachments.
//!
//! Supports `.docx` (OOXML), `.hwpx` (KS X 6101 OWPML), `.hwp` (HWP 5.0 OLE2), and
//! `.doc` (Word 97-2003 OLE2) without external binaries, network calls, or `unsafe` code.
//! Format detection inspects byte signatures and internal package/stream layout rather
//! than trusting client-supplied extensions or MIME types. Corrupt, truncated,
//! encrypted, or adversarial inputs always fail open to an empty string within strict
//! CPU and memory bounds.

mod capture;
mod cfb;
mod diff;
mod doc;
mod document;
mod docx_structured;
mod hwp;
mod hwp_structured;
mod hwpx_structured;
mod normalize;
mod xml;
mod xml_strict;
mod zip_docs;

use std::fmt;

use cfb::{CFB_SIGNATURE, Cfb};
use normalize::TextCollector;

pub(crate) use capture::{CaptureReader, CapturedUpload};
pub use diff::{
    DIFF_CONTEXT_LINES, DiffSummary, MAX_DIFF_EDIT_DISTANCE, MAX_DIFF_INPUT_BYTES, MAX_DIFF_LINES,
    MAX_DIFF_OPS, MAX_DIFF_OUTPUT_LINES, compute_line_diff, is_text_diffable_extension,
};
pub use document::{
    DocBlock, DocTableCell, DocTableData, DocTableRow, DocumentFormat, ExtractDocumentError,
    ExtractedDocument, extract_document,
};
pub use normalize::MAX_EXTRACTED_BYTES;

/// Cumulative decompressed/stream-read byte budget per file (32 MiB).
pub const MAX_UNPACKED_BYTES: u64 = 32 * 1024 * 1024;

/// Largest raw uploaded file buffered in memory for synchronous/blocking text extraction
/// (32 MiB). Larger files fail open to empty extracted text while keeping filename search.
pub const MAX_EXTRACT_INPUT_BYTES: usize = 32 * 1024 * 1024;

/// Number of leading bytes inspected to decide whether an upload could be a ZIP or OLE2
/// document container before buffering its payload.
pub const MAGIC_PREFIX_LEN: usize = 8;

/// ZIP local-file-header signature (`PK\x03\x04`).
const ZIP_LOCAL_HEADER: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
/// ZIP empty-archive EOCD signature (`PK\x05\x06`).
const ZIP_EMPTY_ARCHIVE: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];

/// Whether `prefix` begins with a ZIP or OLE2 Compound File signature that could belong
/// to a supported document format (`.docx`, `.hwpx`, `.hwp`, `.doc`).
#[must_use]
pub fn may_have_extractable_text(prefix: &[u8]) -> bool {
    let is_zip =
        prefix.len() >= 4 && (prefix[..4] == ZIP_LOCAL_HEADER || prefix[..4] == ZIP_EMPTY_ARCHIVE);
    let is_cfb = prefix.len() >= CFB_SIGNATURE.len() && prefix[..8] == CFB_SIGNATURE;
    is_zip || is_cfb
}

/// Whether a lower-cased or mixed-case dotted file extension may carry extractable
/// document text.
///
/// Binary media, image, archive, and installer extensions (such as `.mp4`, `.mov`,
/// `.png`, `.jpg`, `.zip`, `.dmg`) return `false` so callers avoid unnecessary object
/// storage `GET` requests. An empty extension (`""`) returns `false`; callers that inspect
/// extensionless objects handle `""` explicitly via magic-prefix sniffing.
#[must_use]
pub fn may_have_extractable_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        ".pdf"
            | ".docx"
            | ".xlsx"
            | ".pptx"
            | ".hwp"
            | ".hwpx"
            | ".doc"
            | ".txt"
            | ".md"
            | ".markdown"
            | ".csv"
            | ".tsv"
            | ".json"
    )
}

/// Normalized plain text extracted from an attachment together with whether any byte or
/// unpacked-stream limit truncated the output.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ExtractedText {
    /// Normalized UTF-8 plain text (at most [`MAX_EXTRACTED_BYTES`]).
    pub text: String,
    /// Whether extraction stopped early at [`MAX_EXTRACTED_BYTES`], [`MAX_UNPACKED_BYTES`],
    /// or [`MAX_EXTRACT_INPUT_BYTES`].
    pub truncated: bool,
}

impl ExtractedText {
    /// Empty non-truncated extraction output.
    pub const EMPTY: Self = Self {
        text: String::new(),
        truncated: false,
    };
}

impl fmt::Debug for ExtractedText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExtractedText")
            .field("text_bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Extracts normalized searchable UTF-8 plain text from `bytes` (at most
/// [`MAX_EXTRACTED_BYTES`]) and reports whether extraction hit a size/budget ceiling.
///
/// Unsupported, encrypted, corrupt, truncated, or over-limit inputs never panic.
#[must_use]
pub fn extract_file_text_with_status(bytes: &[u8]) -> ExtractedText {
    if bytes.len() < 4 {
        return ExtractedText::EMPTY;
    }
    if bytes.len() > MAX_EXTRACT_INPUT_BYTES {
        return ExtractedText {
            text: String::new(),
            truncated: may_have_extractable_text(bytes),
        };
    }
    let mut budget = MAX_UNPACKED_BYTES;
    let mut out = TextCollector::new();

    if bytes.get(..4) == Some(ZIP_LOCAL_HEADER.as_slice())
        || bytes.get(..4) == Some(ZIP_EMPTY_ARCHIVE.as_slice())
    {
        if zip_docs::extract_zip_document(bytes, &mut budget, &mut out) {
            let truncated = out.is_full() || budget == 0;
            return ExtractedText {
                text: out.finish(),
                truncated,
            };
        }
        return ExtractedText::EMPTY;
    }

    if bytes.get(..8) == Some(CFB_SIGNATURE.as_slice())
        && let Some(cfb) = Cfb::parse(bytes)
    {
        if hwp::extract_hwp(&cfb, &mut budget, &mut out) {
            let truncated = out.is_full() || budget == 0;
            return ExtractedText {
                text: out.finish(),
                truncated,
            };
        }
        if doc::extract_doc(&cfb, &mut budget, &mut out) {
            let truncated = out.is_full() || budget == 0;
            return ExtractedText {
                text: out.finish(),
                truncated,
            };
        }
    }

    ExtractedText::EMPTY
}

/// Extracts normalized searchable UTF-8 plain text from `bytes` (at most
/// [`MAX_EXTRACTED_BYTES`]).
///
/// Unsupported, encrypted, corrupt, truncated, or over-limit inputs return an empty
/// string and never panic.
#[must_use]
pub fn extract_file_text(bytes: &[u8]) -> String {
    extract_file_text_with_status(bytes).text
}

/// Runs [`extract_file_text_with_status`] on a blocking worker thread when `bytes` is a
/// candidate document container.
///
/// # Errors
///
/// Returns `Err` only if the blocking worker task panicked or was cancelled.
pub(crate) async fn extract_file_text_async_with_status(
    bytes: Vec<u8>,
) -> Result<ExtractedText, tokio::task::JoinError> {
    if !may_have_extractable_text(&bytes) {
        return Ok(ExtractedText::EMPTY);
    }
    if bytes.len() > MAX_EXTRACT_INPUT_BYTES {
        return Ok(ExtractedText {
            text: String::new(),
            truncated: true,
        });
    }
    tokio::task::spawn_blocking(move || extract_file_text_with_status(&bytes)).await
}

/// Runs [`extract_file_text`] on a blocking worker thread when `bytes` is a candidate
/// document container, failing open to an empty string on any task error.
pub async fn extract_file_text_async(bytes: Vec<u8>) -> String {
    match extract_file_text_async_with_status(bytes).await {
        Ok(extracted) => extracted.text,
        Err(error) => {
            tracing::warn!(%error, "attachment text extraction task failed; continuing without text");
            String::new()
        }
    }
}

#[cfg(test)]
mod document_tests;
#[cfg(any(test, feature = "test-util"))]
pub mod fixtures;
#[cfg(test)]
mod tests;
