//! The parent: starts a child, hands it the collection, reads its answer frame by frame
//! as it comes ([`Assembler`]), and kills it at the deadline or at the first frame it
//! may not write.

use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_confine::{Confinement, Death, Starter};
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::Semaphore;

use crate::Limits;
use crate::child::{CHILD_ARGUMENT, CONFINEMENT_ARGUMENT};
use crate::collection::Collection;
use crate::error::{ProtocolError, ReadError};
use crate::wire::assemble::{Assembler, Step};
use crate::wire::{FRAME_HEAD_BYTES, REPLY_MAGIC, Refusal, Request};

/// How long a child has to say what confines it.
const CONFINEMENT_WITHIN: Duration = Duration::from_secs(30);

/// How a child is started: an executable whose `main` calls [`crate::run_if_child`],
/// and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildCommand {
    /// The executable to start.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
}

impl ChildCommand {
    /// The executable this process runs, as the child: what the server passes (on Linux
    /// the file it was started from, even if another was put at its path since).
    ///
    /// # Errors
    ///
    /// Returns why the path of the running executable is not known.
    pub fn this_executable() -> io::Result<Self> {
        fvoci_confine::this_executable().map(Self::of_executable)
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

/// Reads the collections of Anki decks, each in a child that [`ChildCommand`] starts,
/// with a bounded number of children at once.
///
/// A server builds one and shares it. A child's memory is bounded by
/// [`Limits::address_space_bytes`] (on Linux; elsewhere it is not limited), so the
/// children of one reader take at most so many times that. A call that finds every
/// child busy waits for one until its deadline.
///
/// The children are started on a thread of the reader's own, which lasts as long as it
/// ([`Starter`]): the signal that ends a child with the server follows the thread that
/// started it. So the reader may be called from any thread.
#[derive(Debug)]
pub struct Reader {
    source: Source,
}

#[derive(Debug)]
enum Source {
    Children {
        command: ChildCommand,
        children: Arc<Semaphore>,
        starter: Starter,
    },
    #[cfg(feature = "test-util")]
    InProcess,
}

impl Reader {
    /// A reader that starts `command`, with at most `max_children` children at once.
    ///
    /// # Errors
    ///
    /// If the thread that starts the children cannot be started.
    pub fn new(command: ChildCommand, max_children: NonZeroUsize) -> io::Result<Self> {
        Ok(Self {
            source: Source::Children {
                command,
                children: Arc::new(Semaphore::new(max_children.get())),
                starter: Starter::start("anki-collection-children")?,
            },
        })
    }

    /// A reader that reads in this process, with SQLite of its own, no child and no
    /// confinement: for the tests, which write the collections they read.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn in_process() -> Self {
        Self {
            source: Source::InProcess,
        }
    }

    /// Reads the collection at `path`, a copy nothing else writes, within `limits` and
    /// before `deadline`: in a child, at once if fewer children than the reader holds
    /// are reading, else when one of them ends. Dropping the future gives up the wait,
    /// or kills the child.
    ///
    /// # Errors
    ///
    /// Why there is no collection: the file ([`ReadError::NotAnki`],
    /// [`ReadError::Unreadable`]), a limit ([`ReadError::TooLarge`],
    /// [`ReadError::TooManyCards`], [`ReadError::TimedOut`], [`ReadError::Killed`]), the
    /// machine ([`ReadError::Unavailable`]) or the child ([`ReadError::Protocol`]).
    pub async fn read(
        &self,
        path: &Path,
        limits: &Limits,
        deadline: Instant,
    ) -> Result<Collection, ReadError> {
        let file = File::open(path).await.map_err(ReadError::Unavailable)?;
        let bytes = file.metadata().await.map_err(ReadError::Unavailable)?.len();
        if bytes > limits.collection_bytes.get() {
            return Err(ReadError::TooLarge {
                bytes,
                limit: limits.collection_bytes,
            });
        }
        if bytes == 0 {
            return Err(ReadError::NotAnki("it is empty".to_owned()));
        }
        match &self.source {
            Source::Children {
                command,
                children,
                starter,
            } => {
                let command = command.clone();
                let collection = Some((file, bytes));
                self.in_child(command, children, starter, *limits, collection, deadline)
                    .await
            }
            #[cfg(feature = "test-util")]
            Source::InProcess => in_process(file, *limits, deadline).await,
        }
    }

    /// What confines the children on this host: a child takes every step it takes
    /// before it reads, and says what held. A server asks once, as it starts, to say so.
    ///
    /// # Errors
    ///
    /// As [`Reader::read`]: [`ReadError::Unavailable`] if the child could not confine
    /// itself, and refuses every deck on this host; [`ReadError::Killed`] if it died of
    /// it (its filter of system calls is wrong for this host).
    pub async fn confinement(&self) -> Result<Confinement, ReadError> {
        let (command, children, starter) = match &self.source {
            Source::Children {
                command,
                children,
                starter,
            } => (command, children, starter),
            #[cfg(feature = "test-util")]
            Source::InProcess => {
                return Err(ReadError::Unavailable(io::Error::other(
                    "a reader in process has no child",
                )));
            }
        };
        let mut command = command.clone();
        command.args.push(CONFINEMENT_ARGUMENT.into());
        let deadline = Instant::now() + CONFINEMENT_WITHIN;
        let report = self
            .in_child(
                command,
                children,
                starter,
                Limits::default(),
                None,
                deadline,
            )
            .await?;
        report
            .decks
            .get(&0)
            .and_then(|report| Confinement::of_report(report))
            .ok_or(ReadError::Protocol(ProtocolError::Garbled(
                "it did not say what confines it",
            )))
    }

    /// Reads `collection` in a child `command` starts, once one of `children` is free,
    /// started on `starter`'s thread.
    async fn in_child(
        &self,
        command: ChildCommand,
        children: &Arc<Semaphore>,
        starter: &Starter,
        limits: Limits,
        collection: Option<(File, u64)>,
        deadline: Instant,
    ) -> Result<Collection, ReadError> {
        let within = deadline.saturating_duration_since(Instant::now());
        let acquire = Arc::clone(children).acquire_owned();
        // The semaphore is never closed: no child free before the deadline is all.
        let Ok(Ok(child)) = tokio::time::timeout_at(deadline.into(), acquire).await else {
            return Err(ReadError::TimedOut(within));
        };
        let reading = async move {
            let read = exchange(&command, &limits, collection, deadline).await;
            drop(child);
            read
        };
        // Only the reader's end ends the starter, and the reader is borrowed here.
        starter.run(reading).await.unwrap_or_else(|_ended| {
            Err(ReadError::Unavailable(io::Error::other(
                "the thread that starts the children ended",
            )))
        })
    }
}

/// Starts a child, hands it the request and `collection`, and reads its answer.
async fn exchange(
    command: &ChildCommand,
    limits: &Limits,
    collection: Option<(File, u64)>,
    deadline: Instant,
) -> Result<Collection, ReadError> {
    let within = deadline.saturating_duration_since(Instant::now());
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
async fn receive(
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

/// What the answer of a child that ended with `status` says, its request having been
/// `sent`.
fn judge(
    sent: &io::Result<()>,
    answer: Option<Result<Collection, Refusal>>,
    status: ExitStatus,
    limits: &Limits,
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
            Refusal::Unavailable(detail) => ReadError::Unavailable(io::Error::other(detail)),
        }),
        Some(Ok(_)) if sent.is_err() => Err(ReadError::Protocol(ProtocolError::Garbled(
            "it answered without reading the collection",
        ))),
        Some(Ok(collection)) => Ok(collection),
    }
}

/// Reads the collection `file` in this process ([`Reader::in_process`]).
#[cfg(feature = "test-util")]
async fn in_process(
    mut file: File,
    limits: Limits,
    deadline: Instant,
) -> Result<Collection, ReadError> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .await
        .map_err(ReadError::Unavailable)?;
    let answer = tokio::task::spawn_blocking(move || {
        crate::child::answer_in_process(&bytes, &limits, deadline)
    })
    .await
    .map_err(|error| ReadError::Unavailable(io::Error::other(error)))?
    .map_err(ReadError::Unavailable)?;
    let answer = receive(answer.as_slice(), &limits).await?;
    if Instant::now() >= deadline {
        return Err(ReadError::TimedOut(Duration::ZERO));
    }
    judge(&Ok(()), answer, ExitStatus::default(), &limits)
}
