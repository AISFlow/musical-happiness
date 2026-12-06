//! The reader: the one module that names the PDF library, private to the child, so
//! that nothing outside the child can read a PDF in its own process.

use std::io::{self, Write};

use pdf_oxide::PdfDocument;
use pdf_oxide::error::Error as PdfError;

use crate::page::{LimitReached, PageNumber};
use crate::text;
use crate::wire::{self, ChildLimits, Refusal};

/// Reads the pages of `pdf` within `limits` and writes the answer to `output`: the
/// frames of its pages and their end, or a refusal.
///
/// # Errors
///
/// Fails only if `output` cannot be written; what is wrong with the PDF is the answer.
pub(super) fn answer(
    pdf: Vec<u8>,
    limits: &ChildLimits,
    output: &mut impl Write,
) -> io::Result<()> {
    match open(pdf) {
        Ok((document, count)) => {
            let truncated = pages(&document, count, limits, output)?;
            wire::write_end(output, truncated)
        }
        Err(refusal) => wire::write_refusal(output, &refusal),
    }
}

/// The document of `pdf`, opened with the empty password if it is encrypted as a
/// viewer opens it, and how many pages it has.
fn open(pdf: Vec<u8>) -> Result<(PdfDocument, usize), Refusal> {
    let document = PdfDocument::from_bytes(pdf).map_err(refusal)?;
    if document.is_encrypted() && !document.authenticate(b"").map_err(refusal)? {
        return Err(Refusal::Encrypted);
    }
    let count = document.page_count().map_err(refusal)?;
    Ok((document, count))
}

/// Why the reader's `error` gives no pages.
fn refusal(error: PdfError) -> Refusal {
    match error {
        PdfError::EncryptedPdf => Refusal::Encrypted,
        other => Refusal::Malformed(other.to_string()),
    }
}

/// Writes the frames of the first `count` pages of `document` until a limit is
/// reached; the limit that was. A page the reader fails on is written as unreadable,
/// and the pages after it are read.
fn pages(
    document: &PdfDocument,
    count: usize,
    limits: &ChildLimits,
    output: &mut impl Write,
) -> io::Result<Option<LimitReached>> {
    let page_limit = usize::try_from(limits.page_text_bytes.get()).map_err(io::Error::other)?;
    let mut text_left = limits.total_text_bytes.get();
    let mut truncated = None;
    for index in 0..count {
        let Some(number) = u32::try_from(index + 1)
            .ok()
            .and_then(PageNumber::new)
            .filter(|number| number.get() <= limits.pages.get())
        else {
            return Ok(Some(LimitReached::Pages));
        };
        // A page past a spent budget could only cost time, or end the child and the
        // pages already read with it: the reader read every page once on the first
        // (running headers and footers), and reads a page again to give its text.
        if text_left == 0 {
            return Ok(Some(LimitReached::TotalText));
        }
        let Ok(raw) = document.extract_text(index) else {
            wire::write_unreadable(output, number)?;
            output.flush()?;
            continue;
        };
        // Past the size of the address space, the text left does not limit a page.
        let room = usize::try_from(text_left).map_or(page_limit, |left| left.min(page_limit));
        let cleaned = text::clean(&raw, room);
        wire::write_page(output, number, &cleaned.text)?;
        // Each page goes to the parent as it is read: a page after it that ends the
        // child does not take it along.
        output.flush()?;
        text_left -= u64::try_from(cleaned.text.len()).map_err(io::Error::other)?;
        if cleaned.cut {
            if room < page_limit {
                return Ok(Some(LimitReached::TotalText));
            }
            truncated = Some(LimitReached::PageText);
        }
    }
    Ok(truncated)
}
