//! The crate as the server uses it: a real child, PDFs made in the tests (hostile ones
//! among them), and children that misbehave on purpose.

mod concurrency;
#[cfg(target_os = "linux")]
mod confinement;
mod fixtures;
mod hostile;
mod protocol;
mod reading;

use std::path::PathBuf;

use fvoci_pdf_text::{ChildCommand, ExtractError, Extraction, Extractor, Limits};

/// The child of this crate's tests.
fn child() -> ChildCommand {
    ChildCommand::of_executable(PathBuf::from(env!("CARGO_BIN_EXE_fvoci-pdf-text-child")))
}

/// The text of `pdf` read by the tests' child within `limits`.
async fn extract_within(limits: &Limits, pdf: &[u8]) -> Result<Extraction, ExtractError> {
    Extractor::new(child(), *limits).extract(pdf.to_vec()).await
}

/// The text of `pdf` read by the tests' child within the default limits.
async fn extract(pdf: &[u8]) -> Result<Extraction, ExtractError> {
    extract_within(&Limits::default(), pdf).await
}

/// Each page's number and text.
fn texts(extraction: &Extraction) -> Vec<(u32, &str)> {
    extraction
        .pages()
        .iter()
        .map(|page| (page.number().get(), page.text()))
        .collect()
}
