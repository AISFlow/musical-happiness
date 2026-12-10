//! The exchange with one child: it is started, handed the request and the collection,
//! and its answer is read frame by frame as it comes ([`Assembler`]); it is killed at
//! the deadline or at the first frame it may not write, and what it said is judged.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Instant;

use fvoci_confine::Death;
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use super::ChildCommand;
use crate::Limits;
use crate::collection::Collection;
use crate::error::{ProtocolError, ReadError};
use crate::wire::assemble::{Assembler, Step};
use crate::wire::{FRAME_HEAD_BYTES, REPLY_MAGIC, Refusal, Request};

/// Starts a child, unless `deadline` has come (a wait for a place or for memory answered
/// as it came, or the starter's thread came to this late), hands it the request and
/// `collection`, and reads its answer.
pub(super) async fn exchange(
    command: &ChildCommand,
    limits: &Limits,
    collection: Option<(File, u64)>,
    deadline: Instant,
) -> Result<Collection, ReadError> {
    let within = deadline.saturating_duration_since(Instant::now());
    if within.is_zero() {
        return Err(ReadError::TimedOut(within));
    }
    // No `pre_exec` hook: one would run in the copy of a server of many threads. The
    // child confines itself instead, and the request names this process.
    let mut child = Command::new(&command.program)
        .args(&command.args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(ReadError::Unavailable)?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        end(&mut child).await;
        return Err(ReadError::Unavailable(io::Error::other(
            "the pipes of the child were not made",
        )));
    };
    let held = if collection.is_some() {
        Held::File
    } else {
        Held::Nothing
    };
    let request = Request {
        collection_bytes: collection.as_ref().map_or(0, |(_, bytes)| *bytes),
        limits: *limits,
        within,
        parent: std::process::id(),
    }
    .encode();
    let talk = async {
        // A broken answer ends the exchange at once, whatever the input is waiting on.
        let (sent, answer) = tokio::try_join!(
            async { Ok::<_, ReadError>(send(stdin, &request, collection).await) },
            receive(stdout, limits),
        )?;
        Ok::<_, ReadError>((sent, answer, child.wait().await))
    };
    match tokio::time::timeout_at(deadline.into(), talk).await {
        Ok(Ok((sent, answer, status))) => judge(
            &sent,
            answer,
            status.map_err(ReadError::Unavailable)?,
            limits,
            held,
        ),
        Ok(Err(error)) => {
            end(&mut child).await;
            Err(error)
        }
        Err(_elapsed) => {
            end(&mut child).await;
            Err(ReadError::TimedOut(within))
        }
    }
}

/// Writes the request and the collection to the child's input, and closes it.
async fn send(
    mut stdin: ChildStdin,
    request: &[u8],
    collection: Option<(File, u64)>,
) -> io::Result<()> {
    stdin.write_all(request).await?;
    if let Some((file, bytes)) = collection {
        tokio::io::copy(&mut file.take(bytes), &mut stdin).await?;
    }
    stdin.shutdown().await
}

/// Reads the child's answer to its end: `None` if it ended before its end frame.
pub(super) async fn receive(
    output: impl AsyncRead + Unpin,
    limits: &Limits,
) -> Result<Option<Result<Collection, Refusal>>, ReadError> {
    let garbled = |reason| ReadError::Protocol(ProtocolError::Garbled(reason));
    let bound = Assembler::bound(limits);
    let mut input = BufReader::new(output);
    let mut magic = [0; REPLY_MAGIC.len()];
    if !fill(&mut input, &mut magic).await? {
        return Ok(None);
    }
    if magic != REPLY_MAGIC {
        return Err(garbled("it does not begin as an answer"));
    }
    let mut assembler = Assembler::new(limits);
    let mut total = u64::try_from(REPLY_MAGIC.len()).unwrap_or(u64::MAX);
    let mut body = Vec::new();
    loop {
        let mut head = [0; FRAME_HEAD_BYTES];
        if !fill(&mut input, &mut head).await? {
            return Ok(None);
        }
        let [kind, length @ ..] = head;
        let length = u64::from(u32::from_le_bytes(length));
        let most = assembler
            .most(kind)
            .ok_or(garbled("a frame is of no kind"))?;
        total = total.saturating_add(5).saturating_add(length);
        if length > most || total > bound {
            let bound = if length > most { most } else { bound };
            return Err(ReadError::Protocol(ProtocolError::TooLong { bound }));
        }
        body.clear();
        let read = (&mut input)
            .take(length)
            .read_to_end(&mut body)
            .await
            .map_err(ReadError::Unavailable)?;
        if u64::try_from(read).ok() != Some(length) {
            return Ok(None);
        }
        if let Step::Ended(answer) = assembler.frame(kind, &body).map_err(ReadError::Protocol)? {
            let mut more = [0; 1];
            if input
                .read(&mut more)
                .await
                .map_err(ReadError::Unavailable)?
                != 0
            {
                return Err(garbled("it wrote past its end"));
            }
            return Ok(Some(*answer));
        }
    }
}

/// Fills `buffer` from `input`: `false` if the input ended first.
async fn fill(input: &mut (impl AsyncRead + Unpin), buffer: &mut [u8]) -> Result<bool, ReadError> {
    match input.read_exact(buffer).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(ReadError::Unavailable(error)),
    }
}

/// Kills the child and waits for it, so that it leaves no process behind.
async fn end(child: &mut Child) {
    if let Err(error) = child.kill().await {
        // `kill_on_drop` signals the child again when it is dropped.
        tracing::warn!(%error, "a child reading an Anki deck could not be killed");
    }
}

/// Whether a child was sent a member's file: what it says after is the file's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// It holds a collection: a refusal of any kind refuses the file.
    File,
    /// It was asked what confines it, with no file: a refusal that it could not confine
    /// itself is the host's.
    Nothing,
}

/// What the answer of a child that ended with `status` says, its request having been
/// `sent`, holding what `held` says.
pub(super) fn judge(
    sent: &io::Result<()>,
    answer: Option<Result<Collection, Refusal>>,
    status: ExitStatus,
    limits: &Limits,
    held: Held,
) -> Result<Collection, ReadError> {
    let death = Death::of_status(status).map_err(|status| {
        ReadError::Unavailable(io::Error::other(format!(
            "the child ended with {status}, neither a code nor a signal"
        )))
    })?;
    if let Some(death) = death {
        return Err(ReadError::Killed(death));
    }
    match answer {
        None => Err(ReadError::Protocol(ProtocolError::Garbled(
            "it ended before its answer did",
        ))),
        // A refusal may come before the collection is read, which ends the pipe to it.
        Some(Err(refusal)) => Err(match refusal {
            Refusal::TooManyCards(counted) => ReadError::TooManyCards {
                counted,
                limit: limits.cards.get(),
            },
            Refusal::NotAnki(detail) => ReadError::NotAnki(detail),
            Refusal::Unreadable(detail) => ReadError::Unreadable(detail),
            // A child sent a file may say anything the file made it say: that the host
            // failed it is no more believed than the rest, and refuses the file alone.
            Refusal::Unavailable(detail) if held == Held::File => ReadError::Unreadable(detail),
            Refusal::Unavailable(detail) => ReadError::Unavailable(io::Error::other(detail)),
        }),
        Some(Ok(_)) if sent.is_err() => Err(ReadError::Protocol(ProtocolError::Garbled(
            "it answered without reading the collection",
        ))),
        Some(Ok(collection)) => Ok(collection),
    }
}
