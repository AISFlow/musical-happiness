//! The text of a PDF page by page, read in a child process held to limits.
//!
//! A PDF from a tenant is untrusted: a deflate bomb, an object graph nested past any
//! stack, a cycle of references or a font that inflates can exhaust or end whatever
//! reads it. This crate never reads a PDF in the caller's process. An [`Extractor`],
//! built once, starts a child for each PDF (the server's own executable,
//! [`ChildCommand::this_executable`]), no more children at once than it holds, hands it
//! the bytes on its standard input and reads its answer from its standard output up
//! to a bound. The child sets its own limits of address space and CPU time before it reads
//! a byte of the PDF, and the parent kills it when the wall clock runs out
//! ([`Limits`]). It is a boundary of authority as well: before it reads, the child
//! closes the descriptors it was left, arranges to die with its parent, and shuts
//! itself out of everything but its memory and its pipes: a filter of system calls lets
//! through only what reading needs and kills it at any other call, and Landlock stands
//! behind the filter (the steps are `fvoci-confine`'s, which the reader of an Anki
//! deck's collection takes as well; [`Extractor::confinement`] says what holds on a
//! host, as a child reports it). Whatever the child does, dies, hangs, writes garbage or writes too
//! much, comes back as an [`ExtractError`], never as a panic of the caller; the pages a
//! child wrote before it died or ran out of time come back, marked by how the reading
//! ended ([`Truncation::Killed`], [`Truncation::TimedOut`]).
//!
//! The crate holds both ends of the protocol: [`Extractor`] in the parent, and
//! [`run_if_child`] in the child, which the executable calls first thing in `main`.
//! The PDF library is named in one private module of the child's, so that nothing in
//! the parent can call it in its own process.
//!
//! What comes back ([`Extraction`]) is the text of every page read, numbered from 1 and
//! in Unicode NFC: the pages of a library item (Wave 25B's `library_pages`) and the
//! pages a citation points to (Wave 28A's document answers).
//!
//! # Platforms
//!
//! Linux is the target, and every limit and step of confinement holds there (the filter
//! on `x86_64` and `aarch64`, and on no other architecture the child reads; Landlock
//! from kernel 5.13; the server logs at start what holds). On Unix other
//! than Linux (macOS, the machines of developers, and the BSDs) the child does not set
//! `RLIMIT_AS`, which macOS does not enforce, so its memory is not limited: it is
//! bounded only by its CPU time, the wall clock and the bound of its output, and a
//! deflate bomb can take the machine's memory before either ends it. Nor is it confined
//! beyond the limits of its resources: those of CPU time, processes, files and core
//! dumps, the wall clock and the protocol hold as on Linux. Elsewhere than Unix the
//! crate does not build.

#[cfg(not(unix))]
compile_error!("fvoci-pdf-text starts its child with the process limits of Unix");

mod child;
mod error;
mod extractor;
mod limits;
mod page;
mod parent;
mod text;
mod wire;

#[cfg(all(feature = "test-util", target_os = "linux"))]
pub use child::probe::run_if_probe;
pub use child::{ChildError, run_if_child};
pub use error::{ExtractError, ProtocolError};
pub use extractor::Extractor;
pub use fvoci_confine::{Confinement, Death, MemoryBudget, MemorySource};
pub use limits::Limits;
pub use page::{Extraction, PageNumber, PageText, Truncation};
pub use parent::ChildCommand;
