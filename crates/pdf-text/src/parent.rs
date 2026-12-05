//! The parent: starts a child, hands it the PDF, reads its answer up to a bound, and
//! kills it when the wall clock runs out or it writes too much.

use std::ffi::OsString;
use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::child::CHILD_ARGUMENT;
use crate::error::{Death, ExtractError, ProtocolError};
use crate::limits::Limits;
use crate::page::Extraction;
use crate::wire::{self, Answer, Refusal, Request};

/// How a child is started: an executable whose `main` calls
/// [`crate::run_if_child`], and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildCommand {
    /// The executable to start.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
}

impl ChildCommand {
    /// The executable this process runs, as the child: what the server passes. On
    /// Linux it is the file the server was started from even if another was put at its
    /// path since (an upgrade while it runs): the two speak the same protocol, which
    /// carries a version in its magic. Elsewhere it is the file at the path the process
    /// was started from.
    ///
    /// # Errors
    ///
    /// Returns why the path of the running executable is not known.
    pub fn this_executable() -> io::Result<Self> {
        let running = Path::new("/proc/self/exe");
        if cfg!(target_os = "linux") && running.exists() {
            return Ok(Self::of_executable(running.to_owned()));
        }
        Ok(Self::of_executable(std::env::current_exe()?))
    }

    /// The executable at `program`, as the child: the server's in the tests of the
    /// server, this crate's own in its tests.
    #[must_use]
    pub fn of_executable(program: PathBuf) -> Self {
        Self {
            program,
            args: vec![CHILD_ARGUMENT.into()],
        }
    }
}

/// Reads the text of `pdf`, page by page, in a child that `command` starts, within
/// `limits`. Dropping the future kills the child.
///
/// # Errors
///
/// Says why there is no text: the PDF ([`ExtractError::Encrypted`],
/// [`ExtractError::Malformed`], [`ExtractError::NoTextLayer`]), a limit
/// ([`ExtractError::TooLarge`], [`ExtractError::TimedOut`], [`ExtractError::Killed`]),
/// the machine ([`ExtractError::Unavailable`]) or the child
/// ([`ExtractError::Protocol`]).
pub async fn extract(
    command: &ChildCommand,
    limits: &Limits,
    pdf: &[u8],
) -> Result<Extraction, ExtractError> {
    let bytes = u64::try_from(pdf.len()).unwrap_or(u64::MAX);
    if bytes > limits.input_bytes.get() {
        return Err(ExtractError::TooLarge {
            bytes,
            limit: limits.input_bytes,
        });
    }
    let mut child = Command::new(&command.program)
        .args(&command.args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(ExtractError::Unavailable)?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        end(&mut child).await;
        return Err(ExtractError::Unavailable(io::Error::other(
            "the pipes of the child were not made",
        )));
    };
    let request = Request::new(limits, bytes).encode();
    let bound = wire::reply_bound(limits);
    let exchange = async {
        // A broken answer ends the exchange at once, whatever the input is waiting on;
        // how the input went is judged with the answer.
        let (sent, answer) = tokio::try_join!(
            async { Ok::<_, Broken>(send(stdin, &request, pdf).await) },
            receive(stdout, bound),
        )?;
        Ok((sent, answer, child.wait().await))
    };
    let ended = match tokio::time::timeout(limits.wall_time, exchange).await {
        Ok(Ok(ended)) => ended,
        Ok(Err(broken)) => {
            end(&mut child).await;
            return Err(match broken {
                Broken::TooLong => ExtractError::Protocol(ProtocolError::TooLong { bound }),
                Broken::Failed(error) => ExtractError::Unavailable(error),
            });
        }
        Err(_elapsed) => {
            end(&mut child).await;
            return Err(ExtractError::TimedOut(limits.wall_time));
        }
    };
    let (sent, answer, status) = ended;
    judge(
        &sent,
        &answer,
        status.map_err(ExtractError::Unavailable)?,
        limits,
    )
}

/// Why a child's output could not be read to its end.
enum Broken {
    /// It wrote more than the bound.
    TooLong,
    /// The pipe failed.
    Failed(io::Error),
}

/// Writes the request and the PDF to the child's input, and closes it.
async fn send(mut stdin: ChildStdin, request: &[u8], pdf: &[u8]) -> io::Result<()> {
    stdin.write_all(request).await?;
    stdin.write_all(pdf).await?;
    stdin.shutdown().await
}

/// Reads the child's output to its end, unless it is longer than `bound`.
async fn receive(stdout: ChildStdout, bound: u64) -> Result<Vec<u8>, Broken> {
    let mut answer = Vec::new();
    let read = stdout
        .take(bound.saturating_add(1))
        .read_to_end(&mut answer)
        .await;
    match read {
        Ok(read) if u64::try_from(read).map_or(true, |read| read > bound) => Err(Broken::TooLong),
        Ok(_) => Ok(answer),
        Err(error) => Err(Broken::Failed(error)),
    }
}

/// Kills the child and waits for it, so that it leaves no process behind.
async fn end(child: &mut Child) {
    if let Err(error) = child.kill().await {
        // The error that ends the extraction is the caller's to hear; this one is only
        // logged. `kill_on_drop` signals the child again when it is dropped.
        tracing::warn!(%error, "a child reading a PDF could not be killed");
    }
}

/// What the answer of a child that ended with `status` says, its request having been
/// `sent`.
fn judge(
    sent: &io::Result<()>,
    answer: &[u8],
    status: ExitStatus,
    limits: &Limits,
) -> Result<Extraction, ExtractError> {
    match (status.code(), status.signal()) {
        (Some(0), _) => {}
        (Some(code), _) => return Err(ExtractError::Killed(Death::of_code(code))),
        (None, Some(signal)) => return Err(ExtractError::Killed(Death::of_signal(signal))),
        (None, None) => {
            return Err(ExtractError::Unavailable(io::Error::other(format!(
                "the child ended with {status}, neither a code nor a signal"
            ))));
        }
    }
    match wire::decode_reply(answer, limits).map_err(ExtractError::Protocol)? {
        // A refusal may come before the PDF is read, which ends the pipe to it.
        Answer::Refused(Refusal::Encrypted) => Err(ExtractError::Encrypted),
        Answer::Refused(Refusal::Malformed(detail)) => Err(ExtractError::Malformed(detail)),
        Answer::Refused(Refusal::Unavailable(detail)) => {
            Err(ExtractError::Unavailable(io::Error::other(detail)))
        }
        Answer::Read { .. } if sent.is_err() => Err(ExtractError::Protocol(
            ProtocolError::Garbled("it answered without reading the PDF"),
        )),
        Answer::Read {
            pages,
            unreadable,
            truncated,
        } => Extraction::new(pages, unreadable, truncated).ok_or(ExtractError::NoTextLayer),
    }
}
