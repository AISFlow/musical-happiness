//! The child: the executable started with [`CHILD_ARGUMENT`], which reads one PDF from
//! its standard input and writes its pages to its standard output.
//!
//! It is a boundary of authority as well as of resources: a PDF that takes over the
//! reader finds a process that can reach nothing but its own pipes. The child confines
//! itself in the five steps of `fvoci-confine` ([`Steps`]), each before what it guards
//! against could happen ([`serve`]): it closes the descriptors it was left and arranges
//! to die with its parent first thing, holds itself to the limits of the request before
//! it reads a byte of the PDF, and once the PDF is read shuts itself out of everything
//! but its memory and its pipes (Landlock where the kernel has it, best effort; then a
//! filter of system calls, which must hold).
//!
//! Only then does it hand the PDF to the reader ([`read`], the one module that names
//! the PDF library). Its standard error goes nowhere: the parent starts it with an
//! empty environment and reads only its answer.
//!
//! Started with [`CONFINEMENT_ARGUMENT`] after its own, the child takes the same steps
//! and, in place of reading, reports what held ([`crate::Confinement`]).

#[cfg(all(feature = "test-util", target_os = "linux"))]
pub(crate) mod probe;
mod read;

use std::io::{self, BufWriter, Read, StdoutLock, Write};

use fvoci_confine::{Confine, Confinement, Failure, Resources, Steps};
use thiserror::Error;

use crate::page::PageNumber;
use crate::wire::{self, ChildLimits, REQUEST_BYTES, Refusal, Request};

/// The first argument that starts the executable as the child.
pub(crate) const CHILD_ARGUMENT: &str = "pdf-text-child";

/// The second argument that has the child report its confinement instead of reading.
pub(crate) const CONFINEMENT_ARGUMENT: &str = "confinement";

/// Why the child ended without an answer. The parent sees only that it ended, with a
/// code that is not 0.
#[derive(Debug, Error)]
pub enum ChildError {
    /// What came on the standard input is not a request of the parent's.
    #[error("the input is not a request")]
    Request,
    /// The process that wrote the request is not this one's parent: it ended before the
    /// child could arrange to end with it.
    #[error("the parent that wrote the request has ended")]
    Orphaned,
    /// The input ended before the PDF did, or the output could not be written.
    #[error("the pipe to the parent failed: {0}")]
    Pipe(#[from] io::Error),
}

/// Runs the executable as the child if its first argument is `pdf-text-child`, the
/// argument [`ChildCommand`](crate::ChildCommand) starts it with: `None` if it is not,
/// else how the child ended.
///
/// `main` calls it before anything else: before a runtime, a configuration, a log or a
/// file is opened. As the child it closes every descriptor above 2, which nothing in
/// the process may own yet.
#[must_use]
pub fn run_if_child() -> Option<Result<(), ChildError>> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next()? != CHILD_ARGUMENT {
        return None;
    }
    if arguments
        .next()
        .is_some_and(|argument| argument == CONFINEMENT_ARGUMENT)
    {
        return Some(serve(
            Confine::Fully,
            |_pdf, _limits, confinement, output| report_confinement(&confinement, output),
        ));
    }
    Some(serve(
        Confine::Fully,
        |pdf, limits, _confinement, output| read::answer(pdf, limits, output),
    ))
}

/// In place of reading: says what holds the child, once it took every step, as its one
/// page ([`Confinement::report`]).
fn report_confinement(confinement: &Confinement, output: &mut Output<'_>) -> io::Result<()> {
    let first = PageNumber::new(1).expect("1 is a page number");
    wire::write_page(output, first, &confinement.report())?;
    wire::write_end(output, None)
}

/// The child's output: its standard output, buffered.
pub(crate) type Output<'stdout> = BufWriter<StdoutLock<'stdout>>;

/// Confines this process, reads the request and the PDF from the standard input, and
/// hands the PDF to `reader`, with what confines it; it answers on the standard output.
fn serve(
    confine: Confine,
    reader: impl FnOnce(Vec<u8>, &ChildLimits, Confinement, &mut Output<'_>) -> io::Result<()>,
) -> Result<(), ChildError> {
    // Steps 1 and 2, before anything else; a failure is answered once the answer begins.
    let mut steps = Steps::begin(confine);
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut header = [0; REQUEST_BYTES];
    input.read_exact(&mut header)?;
    let request = Request::decode(&header).ok_or(ChildError::Request)?;
    if steps.orphaned(request.parent) {
        return Err(ChildError::Orphaned);
    }
    wire::write_start(&mut output)?;
    let resources = Resources {
        address_space_bytes: request.limits.address_space_bytes,
        cpu_seconds: request.limits.cpu_seconds,
    };
    if let Err(failure) = steps.hold(&resources) {
        return refuse(&mut output, &failure);
    }
    let pdf = read_pdf(&mut input, request.pdf_bytes)?;
    // Steps 4 and 5: the PDF is read, and nothing but the pipes is left to reach.
    let confinement = match steps.shut() {
        Ok(confinement) => confinement,
        Err(failure) => return refuse(&mut output, &failure),
    };
    reader(pdf, &request.limits, confinement, &mut output)?;
    output.flush()?;
    Ok(())
}

/// Answers that the child is unavailable: a step of its confinement failed.
fn refuse(output: &mut Output<'_>, failure: &Failure) -> Result<(), ChildError> {
    let refusal = Refusal::Unavailable(failure.to_string());
    wire::write_refusal(output, &refusal)?;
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
