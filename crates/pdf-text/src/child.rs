//! The child: the executable started with [`CHILD_ARGUMENT`], which reads one PDF from
//! its standard input and writes its pages to its standard output.
//!
//! It reads the request, holds itself to the limits in it ([`rlimit`]), and only then
//! reads the PDF and hands it to the reader ([`read`], the one module that names the
//! PDF library). It opens no file, socket or process, and its standard error goes
//! nowhere: the parent starts it with an empty environment and reads only its answer.

mod read;
mod rlimit;

use std::io::{self, BufWriter, Read, Write};

use thiserror::Error;

use crate::wire::{self, REQUEST_BYTES, Refusal, Request};

/// The first argument that starts the executable as the child.
pub(crate) const CHILD_ARGUMENT: &str = "pdf-text-child";

/// Why the child ended without an answer. The parent sees only that it ended, with a
/// code that is not 0.
#[derive(Debug, Error)]
pub enum ChildError {
    /// What came on the standard input is not a request of the parent's.
    #[error("the input is not a request")]
    Request,
    /// The input ended before the PDF did, or the output could not be written.
    #[error("the pipe to the parent failed: {0}")]
    Pipe(#[from] io::Error),
}

/// Runs the executable as the child if its first argument is `pdf-text-child`, the
/// argument [`ChildCommand`](crate::ChildCommand) starts it with: `None` if it is not,
/// else how the child ended. `main` calls it before anything
/// else: before a runtime, a configuration or a log.
#[must_use]
pub fn run_if_child() -> Option<Result<(), ChildError>> {
    let argument = std::env::args_os().nth(1)?;
    (argument == CHILD_ARGUMENT).then(run)
}

/// Reads the request and the PDF from the standard input and answers on the standard
/// output.
fn run() -> Result<(), ChildError> {
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut header = [0; REQUEST_BYTES];
    input.read_exact(&mut header)?;
    let request = Request::decode(&header).ok_or(ChildError::Request)?;
    wire::write_start(&mut output)?;
    if let Err(error) = rlimit::hold(&request.limits) {
        let refusal = Refusal::Unavailable(format!("setting the limits failed: {error}"));
        wire::write_refusal(&mut output, &refusal)?;
        output.flush()?;
        return Ok(());
    }
    let pdf = read_pdf(&mut input, request.pdf_bytes)?;
    read::answer(pdf, &request.limits, &mut output)?;
    output.flush()?;
    Ok(())
}

/// The PDF: exactly `length` bytes, and then the end of the input.
fn read_pdf(input: &mut impl Read, length: u64) -> Result<Vec<u8>, ChildError> {
    let capacity = usize::try_from(length).map_err(io::Error::other)?;
    let mut pdf = Vec::with_capacity(capacity);
    input.take(length).read_to_end(&mut pdf)?;
    let mut more = [0; 1];
    if pdf.len() != capacity || input.read(&mut more)? != 0 {
        return Err(ChildError::Request);
    }
    Ok(pdf)
}
