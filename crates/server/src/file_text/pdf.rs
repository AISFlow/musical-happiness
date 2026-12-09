//! Sandboxed PDF text extraction adapter for `file_text` (`get_file_text` and board file
//! attachment uploads), delegating to the 5-layer isolated [`fvoci_pdf_text::Extractor`].
//!
//! Encrypted, scanned (no text layer), malformed, or hostile PDFs always fail open to
//! [`ExtractedText::EMPTY`] so attachment uploads and reads are never blocked.

use std::path::Path;

use fvoci_pdf_text::{ExtractError, Extractor};

use super::{ExtractedText, MAX_EXTRACT_INPUT_BYTES, MAX_EXTRACTED_BYTES};

/// Standard PDF header signature (`%PDF-`).
pub(crate) const PDF_SIGNATURE: &[u8; 5] = b"%PDF-";

/// Returns `true` when `prefix` begins with a PDF header (`%PDF-`).
#[must_use]
pub(crate) fn is_pdf_prefix(prefix: &[u8]) -> bool {
    prefix.len() >= PDF_SIGNATURE.len() && &prefix[..PDF_SIGNATURE.len()] == PDF_SIGNATURE
}

/// Extracts plain text from PDF `bytes` via the sandboxed `extractor`, joining pages with
/// blank lines up to [`MAX_EXTRACTED_BYTES`].
///
/// Permanent unreadable/hostile outcomes (`Encrypted`, `NoTextLayer`, `Malformed`,
/// `TimedOut`, `Killed`, `Protocol`) fail open to `Ok(ExtractedText::EMPTY)`. Transient
/// worker saturation or spawn failures (`Busy`, `Unavailable`) return `Err(error)` so
/// callers skip caching empty text and can retry later.
pub(crate) async fn extract_pdf_bytes_async(
    extractor: &Extractor,
    bytes: &[u8],
) -> Result<ExtractedText, ExtractError> {
    if !is_pdf_prefix(bytes) {
        return Ok(ExtractedText::EMPTY);
    }
    if bytes.len() > MAX_EXTRACT_INPUT_BYTES {
        return Ok(ExtractedText {
            text: String::new(),
            truncated: true,
        });
    }
    match extractor.extract(bytes.to_vec()).await {
        Ok(extraction) => {
            let mut text = String::new();
            let mut truncated = extraction.truncated().is_some();
            for page in extraction.pages() {
                let piece = page.text().trim();
                if piece.is_empty() {
                    continue;
                }
                let sep = if text.is_empty() { "" } else { "\n\n" };
                let remaining = MAX_EXTRACTED_BYTES.saturating_sub(text.len());
                if remaining <= sep.len() {
                    truncated = true;
                    break;
                }
                text.push_str(sep);
                let avail = remaining - sep.len();
                if piece.len() <= avail {
                    text.push_str(piece);
                } else {
                    let mut end = avail;
                    while end > 0 && !piece.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.push_str(&piece[..end]);
                    truncated = true;
                    break;
                }
            }
            Ok(ExtractedText { text, truncated })
        }
        Err(ExtractError::TooLarge { .. }) => Ok(ExtractedText {
            text: String::new(),
            truncated: true,
        }),
        Err(err @ (ExtractError::Busy { .. } | ExtractError::Unavailable(_))) => Err(err),
        Err(error) => {
            tracing::debug!(%error, "PDF file_text extraction yielded no text");
            Ok(ExtractedText::EMPTY)
        }
    }
}

/// Transient error while reading or extracting a staged file path.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PathExtractError {
    #[error("file text blocking task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
    #[error("reading staged file for PDF extraction: {0}")]
    Io(#[from] std::io::Error),
    #[error("transient PDF extraction failure: {0}")]
    Pdf(#[from] ExtractError),
}

/// Reads a staged file at `path` (bounded by [`MAX_EXTRACT_INPUT_BYTES`]) and extracts
/// text: PDFs go through the sandboxed `extractor`, and Office/HWP files go through the
/// pure-Rust synchronous extractor.
pub(crate) async fn extract_path_with_pdf_async(
    extractor: &Extractor,
    path: std::path::PathBuf,
    len: u64,
) -> Result<ExtractedText, PathExtractError> {
    let head = read_head_async(&path).await;
    if is_pdf_prefix(&head) {
        if len > u64::try_from(MAX_EXTRACT_INPUT_BYTES).unwrap_or(u64::MAX) {
            return Ok(ExtractedText {
                text: String::new(),
                truncated: true,
            });
        }
        let bytes = tokio::fs::read(&path).await?;
        return Ok(extract_pdf_bytes_async(extractor, &bytes).await?);
    }
    Ok(super::extract_file_text_from_path_async(path, len).await?)
}

async fn read_head_async(path: &Path) -> Vec<u8> {
    use tokio::io::AsyncReadExt as _;

    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return Vec::new();
    };
    let mut buf = vec![0_u8; super::MAGIC_PREFIX_LEN];
    let n = file.read(&mut buf).await.unwrap_or(0);
    buf.truncate(n);
    buf
}
