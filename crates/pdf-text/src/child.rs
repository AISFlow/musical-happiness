//! The child: the executable started with [`CHILD_ARGUMENT`], which reads one PDF from
//! its standard input and writes its pages to its standard output.
//!
//! It is a boundary of authority as well as of resources: a PDF that takes over the
//! reader finds a process that can reach nothing but its own pipes. The child confines
//! itself in five steps ([`serve`]), each before what it guards against could happen:
//!
//! 1. it closes every descriptor above 2, first thing ([`confine::close_inherited`]);
//! 2. it has the kernel kill it when its parent ends, and ends if its parent is not the
//!    process that wrote the request ([`confine::die_with_parent`]);
//! 3. it holds itself to the limits of the request ([`rlimit::hold`]) and to no new
//!    process ([`rlimit::no_new_processes`]);
//! 4. once the PDF is read: no new privileges, and Landlock shuts it out of every file,
//!    of TCP and of other processes ([`confine::landlock`]);
//! 5. a filter of system calls refuses sockets, the metadata of files and the reach into
//!    other processes ([`confine::seccomp`]).
//!
//! Only then does it hand the PDF to the reader ([`read`], the one module that names
//! the PDF library). Its standard error goes nowhere: the parent starts it with an
//! empty environment and reads only its answer. Steps 1, 2, 4 and 5 are Linux's.

pub(crate) mod confine;
#[cfg(all(feature = "test-util", target_os = "linux"))]
pub(crate) mod probe;
mod read;
mod rlimit;

use std::io::{self, BufWriter, Read, StdoutLock, Write};

use thiserror::Error;

use crate::wire::{self, ChildLimits, REQUEST_BYTES, Refusal, Request};

/// The first argument that starts the executable as the child.
pub(crate) const CHILD_ARGUMENT: &str = "pdf-text-child";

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
    let argument = std::env::args_os().nth(1)?;
    (argument == CHILD_ARGUMENT).then(|| {
        serve(Confine::Fully, |pdf, limits, output| {
            read::answer(pdf, limits, output)
        })
    })
}

/// Whether the child takes the steps that close its authority, or only holds itself to
/// the limits of its resources: the probe of this crate's tests alone asks for the
/// latter, to show what each step closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Confine {
    Fully,
    #[cfg_attr(
        not(all(feature = "test-util", target_os = "linux")),
        expect(dead_code, reason = "only the probe of the tests leaves the steps out")
    )]
    ResourcesOnly,
}

/// The child's output: its standard output, buffered.
pub(crate) type Output<'stdout> = BufWriter<StdoutLock<'stdout>>;

/// Confines this process, reads the request and the PDF from the standard input, and
/// hands the PDF to `reader`, which answers on the standard output.
fn serve(
    confine: Confine,
    reader: impl FnOnce(Vec<u8>, &ChildLimits, &mut Output<'_>) -> io::Result<()>,
) -> Result<(), ChildError> {
    let fully = confine == Confine::Fully;
    // Steps 1 and 2, before anything else; a failure is answered once the answer begins.
    let early = if fully {
        confine::close_inherited().and_then(|()| confine::die_with_parent())
    } else {
        Ok(())
    };
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut header = [0; REQUEST_BYTES];
    input.read_exact(&mut header)?;
    let request = Request::decode(&header).ok_or(ChildError::Request)?;
    if fully && !confine::is_parent(request.parent) {
        return Err(ChildError::Orphaned);
    }
    wire::write_start(&mut output)?;
    if let Err(error) = early {
        return refuse(&mut output, "confining the reader failed", &error);
    }
    if let Err(error) = rlimit::hold(&request.limits) {
        return refuse(&mut output, "setting the limits failed", &error);
    }
    // Step 3's second half: no process or thread from here on.
    if let Err(error) = fully.then(rlimit::no_new_processes).unwrap_or(Ok(())) {
        return refuse(&mut output, "confining the reader failed", &error);
    }
    let pdf = read_pdf(&mut input, request.pdf_bytes)?;
    // Steps 4 and 5: the PDF is read, and nothing but the pipes is left to reach.
    if let Err(error) = fully.then(confine::lock_down).unwrap_or(Ok(())) {
        return refuse(&mut output, "confining the reader failed", &error);
    }
    reader(pdf, &request.limits, &mut output)?;
    output.flush()?;
    Ok(())
}

/// Answers that the child is unavailable: `what` failed with `error`.
fn refuse(output: &mut Output<'_>, what: &str, error: &io::Error) -> Result<(), ChildError> {
    let refusal = Refusal::Unavailable(format!("{what}: {error}"));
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
