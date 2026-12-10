//! The child: the executable started with [`CHILD_ARGUMENT`], which reads one collection
//! from its standard input and writes what it read to its standard output as frames
//! ([`crate::wire`]).
//!
//! It confines itself in the steps of `fvoci-confine` ([`Steps`]), each before what it
//! guards against could happen ([`serve`]): it closes the descriptors it was left and
//! arranges to die with its parent first thing, and holds itself to the limits of the
//! request before it reads a byte of the collection. Then, while it may still open a
//! file, it opens SQLite on an empty database in memory and has it seed its randomness
//! (SQLite's own reads `/dev/urandom` the first time); it reads the collection into
//! memory of SQLite's and puts it in that database's place, unparsed. Only then does it
//! shut itself out of everything but its memory and its pipes (Landlock where the kernel
//! has it, best effort; then a filter of system calls, which must hold), and SQLite
//! reads the file's schema and its rows ([`read`]; its note types are JSON, read in
//! [`models`]). SQLite is called by the child's code alone, and by the fixtures the
//! tests write collections with; the parent's code only opens the member's copy and
//! sends its bytes. The child is the server's own executable, so SQLite is linked into
//! the server: no code of the parent opens a connection, and the layers guard of
//! `cargo xtask check` is what holds that.
//!
//! Started with [`CONFINEMENT_ARGUMENT`] after its own, the child takes the same steps
//! and, in place of reading, reports what held ([`crate::Confinement`]) as the name of
//! the one deck of an empty collection.

mod models;
#[cfg(feature = "test-util")]
mod probe;
pub(crate) mod read;

use std::io::{self, BufWriter, Read, StdoutLock, Write};
use std::ptr::NonNull;
use std::time::Instant;

use fvoci_confine::{Confine, Confinement, Resources, Steps};
use rusqlite::Connection;
use rusqlite::serialize::OwnedData;
use thiserror::Error;

use crate::wire::{Body, REPLY_MAGIC, REQUEST_BYTES, Refusal, Request, refusal_body, tag};

/// The first argument that starts the executable as the child.
pub(crate) const CHILD_ARGUMENT: &str = "anki-collection-child";

/// The second argument that has the child report its confinement instead of reading.
pub(crate) const CONFINEMENT_ARGUMENT: &str = "confinement";

/// Why the child ended without an answer. The parent sees only that it ended, with a
/// code that is not 0.
#[derive(Debug, Error)]
pub enum ChildError {
    /// What came on the standard input is not a request of the parent's, or not as many
    /// bytes of collection as it said.
    #[error("the input is not a request")]
    Request,
    /// The process that wrote the request is not this one's parent: it ended before the
    /// child could arrange to end with it.
    #[error("the parent that wrote the request has ended")]
    Orphaned,
    /// The input ended before the collection did, or the output could not be written.
    #[error("the pipe to the parent failed: {0}")]
    Pipe(#[from] io::Error),
}

/// Runs the executable as the child if its first argument is `anki-collection-child`,
/// the argument [`ChildCommand`](crate::ChildCommand) starts it with: `None` if it is
/// not, else how the child ended.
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
    let second = arguments.next();
    if second
        .as_ref()
        .is_some_and(|argument| argument == CONFINEMENT_ARGUMENT)
    {
        return Some(serve(|_conn, job, output| {
            report_confinement(&job.confinement, output)
        }));
    }
    #[cfg(feature = "test-util")]
    if let Some(probe) = second
        .as_ref()
        .and_then(|argument| argument.to_str())
        .and_then(probe::Probe::named)
    {
        return Some(serve(move |conn, _job, output| probe.run(conn, output)));
    }
    Some(serve(|conn, job, output| {
        read::answer(
            conn,
            &job.request.limits,
            job.request.collection_bytes,
            job.deadline,
            output,
        )
    }))
}

/// What the child was asked, and what holds it.
pub(crate) struct Job {
    pub(crate) request: Request,
    /// When the parent stops waiting: the deadline of every statement.
    pub(crate) deadline: Instant,
    /// What holds the child.
    pub(crate) confinement: Confinement,
}

/// The child's output: its standard output, buffered.
type Output<'stdout> = BufWriter<StdoutLock<'stdout>>;

/// Confines this process, reads the request and the collection from the standard input,
/// puts the collection in a connection's main database, and hands it to `reader`; it
/// answers on the standard output.
fn serve(
    reader: impl FnOnce(&mut Connection, &Job, &mut Output<'_>) -> io::Result<()>,
) -> Result<(), ChildError> {
    // Steps 1 and 2, before anything else; a failure is answered once the answer begins.
    let mut steps = Steps::begin(Confine::Fully);
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut header = [0; REQUEST_BYTES];
    input.read_exact(&mut header)?;
    let request = Request::decode(&header).ok_or(ChildError::Request)?;
    let deadline = Instant::now() + request.within;
    if steps.orphaned(request.parent) {
        return Err(ChildError::Orphaned);
    }
    output.write_all(&REPLY_MAGIC)?;
    let resources = Resources {
        address_space_bytes: request.limits.address_space_bytes,
        cpu_seconds: request.limits.cpu_seconds,
    };
    if let Err(failure) = steps.hold(&resources) {
        return refuse(&mut output, &Refusal::Unavailable(failure.to_string()));
    }
    let mut conn = match take_collection(&mut input, request.collection_bytes)? {
        Ok(conn) => conn,
        Err(refusal) => return refuse(&mut output, &refusal),
    };
    // Steps 4 and 5: the collection is read, and nothing but the pipes is left to reach.
    let confinement = match steps.shut() {
        Ok(confinement) => confinement,
        Err(failure) => return refuse(&mut output, &Refusal::Unavailable(failure.to_string())),
    };
    let job = Job {
        request,
        deadline,
        confinement,
    };
    reader(&mut conn, &job, &mut output)?;
    output.flush()?;
    Ok(())
}

/// A connection ([`read::connect`]) whose main database is the collection: exactly
/// `length` bytes of `input`, and then the end of it. None is put in place for none.
fn take_collection(
    input: &mut impl Read,
    length: u64,
) -> Result<Result<Connection, Refusal>, ChildError> {
    let mut conn = match read::connect() {
        Ok(conn) => conn,
        Err(error) => return Ok(Err(Refusal::Unreadable(error.to_string()))),
    };
    if length > 0 {
        let Some(mut collection) = sqlite_memory(length) else {
            return Ok(Err(Refusal::Unreadable(
                "the collection does not fit the reader's memory".to_owned(),
            )));
        };
        input.read_exact(&mut collection)?;
        mend_header(&mut collection);
        if let Err(error) = read::hold(&mut conn, collection) {
            return Ok(Err(Refusal::Unreadable(error.to_string())));
        }
    }
    let mut more = [0; 1];
    if input.read(&mut more)? != 0 {
        return Err(ChildError::Request);
    }
    Ok(Ok(conn))
}

/// `length` bytes of zeros in memory of SQLite's, which the connection it is handed to
/// frees: `None` if they are not to be had (past the address space).
fn sqlite_memory(length: u64) -> Option<OwnedData> {
    let size = usize::try_from(length).ok()?;
    // SAFETY: `sqlite3_malloc64` takes a size and returns memory of its own, or null.
    let raw = unsafe { rusqlite::ffi::sqlite3_malloc64(length) };
    let raw = NonNull::new(raw.cast::<u8>())?;
    // SAFETY: `raw` points to `size` bytes this function alone holds; they are zeroed,
    // so that the slice the data derefs to is of initialized bytes.
    unsafe { raw.as_ptr().write_bytes(0, size) };
    // SAFETY: `raw` was allocated by `sqlite3_malloc64`, with `size` bytes.
    Some(unsafe { OwnedData::from_raw_nonnull(raw, size) })
}

/// Sets a collection Anki wrote in WAL mode back to a rollback journal: the header's
/// bytes 18 and 19. A database in memory has no `-wal` beside it to read.
pub(crate) fn mend_header(collection: &mut [u8]) {
    if collection.len() >= 20 && collection.starts_with(b"SQLite format 3\0") {
        collection[18] = 1;
        collection[19] = 1;
    }
}

/// Answers that the collection is refused, or that the child is unavailable.
fn refuse(output: &mut Output<'_>, refusal: &Refusal) -> Result<(), ChildError> {
    refusal_body(refusal).write(output, tag::REFUSAL)?;
    output.flush()?;
    Ok(())
}

/// In place of reading: says what holds the child, once it took every step, as the
/// name of the one deck of an empty collection ([`Confinement::report`]).
fn report_confinement(confinement: &Confinement, output: &mut Output<'_>) -> io::Result<()> {
    Body::default().i64(0).write(output, tag::CREATED)?;
    Body::default()
        .i64(0)
        .str(&confinement.report())
        .write(output, tag::DECK)?;
    Body::default().write(output, tag::END)
}

/// The answer a child would write for the collection `bytes`, read in this process: what
/// the tests of this crate and of the server read collections they wrote with.
#[cfg(any(test, feature = "test-util"))]
pub(crate) fn answer_in_process(
    bytes: &[u8],
    limits: &crate::Limits,
    deadline: Instant,
) -> io::Result<Vec<u8>> {
    let mut output = REPLY_MAGIC.to_vec();
    let length = u64::try_from(bytes.len()).map_err(io::Error::other)?;
    match take_collection(&mut &bytes[..], length) {
        Ok(Ok(mut conn)) => read::answer(&mut conn, limits, length, deadline, &mut output)?,
        Ok(Err(refusal)) => refusal_body(&refusal).write(&mut output, tag::REFUSAL)?,
        Err(error) => return Err(io::Error::other(error)),
    }
    Ok(output)
}
