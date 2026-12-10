//! The parent: starts a child, hands it the collection, reads its answer frame by frame
//! as it comes ([`Assembler`]), and kills it at the deadline or at the first frame it
//! may not write.

mod exchange;

use std::ffi::OsString;
use std::io;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_confine::{Confinement, MemoryBudget, MemoryReservation, Starter, Unreserved};
use tokio::fs::File;
use tokio::sync::Semaphore;

use crate::Limits;
use crate::child::{CHILD_ARGUMENT, CONFINEMENT_ARGUMENT};
use crate::collection::Collection;
use crate::error::{ProtocolError, ReadError};
use exchange::exchange;
#[cfg(feature = "test-util")]
use exchange::{Held, judge, receive};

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
/// with a bounded number of children at once, admitted by the memory they may take.
///
/// A server builds one and shares it. A child's memory is bounded by
/// [`Limits::address_space_bytes`] (on Linux; elsewhere it is not limited), and a child
/// is started only once that much is reserved from the [`MemoryBudget`] the server's
/// readers share, so that their children's limits, summed, fit it. A call that finds
/// every child busy, or no room in the budget, waits until its deadline; one larger than
/// the whole budget is refused at once. No child is started past the deadline.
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
        memory: MemoryBudget,
        starter: Starter,
    },
    #[cfg(feature = "test-util")]
    InProcess,
}

/// The memory the children of the server's readers, of PDFs and of Anki decks, take
/// together on this host ([`MemoryBudget::of_this_host`]): the least `memory.max` of the
/// server's cgroup on its way to the root, or `configured` if it is less or if no cgroup
/// sets one, else the host's, less `headroom`. The server asks it of the reader, as it
/// asks for the reader: `fvoci-confine` is the readers' to name.
#[must_use]
pub fn memory_of_this_host(configured: Option<NonZeroU64>, headroom: u64) -> MemoryBudget {
    MemoryBudget::of_this_host(configured, headroom)
}

impl Reader {
    /// A reader that starts `command`, with at most `max_children` children at once,
    /// each once its address space is reserved from `memory`.
    ///
    /// # Errors
    ///
    /// If the thread that starts the children cannot be started.
    pub fn new(
        command: ChildCommand,
        max_children: NonZeroUsize,
        memory: MemoryBudget,
    ) -> io::Result<Self> {
        Ok(Self {
            source: Source::Children {
                command,
                children: Arc::new(Semaphore::new(max_children.get())),
                memory,
                starter: Starter::start("anki-collection-children")?,
            },
        })
    }

    /// A reader of one child at a time, admitted by its number alone: one that asks a
    /// child what confines it ([`Self::confinement`]) and reads no deck.
    ///
    /// # Errors
    ///
    /// If the thread that starts the children cannot be started.
    pub fn of_one_child(command: ChildCommand) -> io::Result<Self> {
        Self::new(command, NonZeroUsize::MIN, MemoryBudget::unbounded())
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
    /// are reading and its memory fits, else when enough of them end. Dropping the
    /// future gives up the wait, or kills the child. A collection is given only if it
    /// was read before `deadline`.
    ///
    /// # Errors
    ///
    /// Why there is no collection: the file ([`ReadError::NotAnki`],
    /// [`ReadError::Unreadable`]), a limit ([`ReadError::TooLarge`],
    /// [`ReadError::TooManyCards`], [`ReadError::TimedOut`], [`ReadError::Killed`]), the
    /// memory the children take together ([`ReadError::Busy`]), the machine
    /// ([`ReadError::Unavailable`]) or the child ([`ReadError::Protocol`]).
    pub async fn read(
        &self,
        path: &Path,
        limits: &Limits,
        deadline: Instant,
    ) -> Result<Collection, ReadError> {
        let within = deadline.saturating_duration_since(Instant::now());
        let opened = async {
            let file = File::open(path).await?;
            let bytes = file.metadata().await?.len();
            Ok::<_, io::Error>((file, bytes))
        };
        // A file system that hangs is the deadline's as well.
        let (file, bytes) = tokio::time::timeout_at(deadline.into(), opened)
            .await
            .map_err(|_elapsed| ReadError::TimedOut(within))?
            .map_err(ReadError::Unavailable)?;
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
                memory,
                starter,
            } => {
                let command = command.clone();
                let collection = Some((file, bytes));
                let child = Admission {
                    children,
                    memory,
                    starter,
                };
                child.read(command, *limits, collection, deadline).await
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
        // A budget of its own, for the one child: what it says holds whatever the
        // server's children take.
        let alone = MemoryBudget::unbounded();
        let (command, child) = match &self.source {
            Source::Children {
                command,
                children,
                memory: _,
                starter,
            } => {
                let child = Admission {
                    children,
                    memory: &alone,
                    starter,
                };
                (command, child)
            }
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
        let report = child
            .read(command, Limits::default(), None, deadline)
            .await?;
        report
            .decks
            .get(&0)
            .and_then(|report| Confinement::of_report(report))
            .ok_or(ReadError::Protocol(ProtocolError::Garbled(
                "it did not say what confines it",
            )))
    }
}

/// What a child of a reader is started with: a place among its children, its memory,
/// and the thread that starts it.
struct Admission<'reader> {
    children: &'reader Arc<Semaphore>,
    memory: &'reader MemoryBudget,
    starter: &'reader Starter,
}

impl Admission<'_> {
    /// Reads `collection` in a child `command` starts, once one of the children is free
    /// and its address space is reserved, started on the starter's thread if the
    /// deadline has not come ([`exchange`]); a collection read past it is none.
    async fn read(
        &self,
        command: ChildCommand,
        limits: Limits,
        collection: Option<(File, u64)>,
        deadline: Instant,
    ) -> Result<Collection, ReadError> {
        let within = deadline.saturating_duration_since(Instant::now());
        let acquire = Arc::clone(self.children).acquire_owned();
        // The semaphore is never closed: no child free before the deadline is all.
        let Ok(Ok(child)) = tokio::time::timeout_at(deadline.into(), acquire).await else {
            return Err(ReadError::TimedOut(within));
        };
        let memory = reserve(self.memory, &limits, deadline).await?;
        let reading = async move {
            let read = exchange(&command, &limits, collection, deadline).await;
            drop((child, memory));
            read
        };
        // Only the reader's end ends the starter, and the reader is borrowed here.
        let read = self.starter.run(reading).await.unwrap_or_else(|_ended| {
            Err(ReadError::Unavailable(io::Error::other(
                "the thread that starts the children ended",
            )))
        })?;
        // The deadline is looked at once the answer is in: a wait for it polls the answer
        // first, and the starter's thread may have come to it late.
        if Instant::now() >= deadline {
            return Err(ReadError::TimedOut(within));
        }
        Ok(read)
    }
}

/// The address space of a child within `limits`, reserved from `memory` before
/// `deadline`.
async fn reserve(
    memory: &MemoryBudget,
    limits: &Limits,
    deadline: Instant,
) -> Result<MemoryReservation, ReadError> {
    let address_space = limits.address_space_bytes.get();
    memory
        .reserve(address_space, deadline)
        .await
        .map_err(|unreserved| match unreserved {
            Unreserved::Busy => ReadError::Busy,
            Unreserved::NeverFits { wanted, budget } => {
                ReadError::Unavailable(io::Error::other(format!(
                    "a child of {wanted} bytes of address space never fits in the {budget} \
                     bytes the readers' children may take together"
                )))
            }
        })
}

/// Reads the collection `file` in this process ([`Reader::in_process`]).
#[cfg(feature = "test-util")]
async fn in_process(
    mut file: File,
    limits: Limits,
    deadline: Instant,
) -> Result<Collection, ReadError> {
    use tokio::io::AsyncReadExt as _;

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
    let ended = std::process::ExitStatus::default();
    judge(&Ok(()), answer, ended, &limits, Held::File)
}

#[cfg(test)]
mod tests;
