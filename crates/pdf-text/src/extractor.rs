//! The extractor: what a server builds once to read PDFs, how many children it lets read
//! at once, and the thread that starts them.

use std::io;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::JoinHandle;

use crate::child::CONFINEMENT_ARGUMENT;
use crate::confinement::Confinement;
use crate::error::{ExtractError, ProtocolError};
use crate::limits::Limits;
use crate::page::{Extraction, PageText};
use crate::parent::{self, ChildCommand};

/// Reads the text of PDFs, each in a child that [`ChildCommand`] starts and that
/// [`Limits`] holds, with a bounded number of children at once.
///
/// A server builds one and shares it. A child's memory is bounded by
/// [`Limits::address_space_bytes`] (on Linux; elsewhere it is not limited), so the
/// children of one extractor take at most so many times that, however many PDFs arrive
/// together. A call that finds every child busy waits for one, behind a bounded number
/// of others and for at most [`Limits::wall_time`]; past either it is
/// [`ExtractError::Busy`].
///
/// The children are started on a thread of the extractor's own, which lasts as long as
/// it: a child ends when the thread that started it ends (the death signal that ends it
/// with the server, `PR_SET_PDEATHSIG`, follows the thread, not the process), and a
/// thread of a runtime's blocking pool ends once it has been idle a while. So the
/// extractor may be called from any thread.
#[derive(Debug)]
pub struct Extractor {
    command: ChildCommand,
    limits: Limits,
    max_children: NonZeroUsize,
    max_waiting: usize,
    children: Arc<Semaphore>,
    waiting: AtomicUsize,
    starter: Starter,
}

impl Extractor {
    /// An extractor that starts `command` within `limits`, with as many children at once
    /// as this host holds and twice as many calls waiting.
    ///
    /// As many children as the host has cores (as `available_parallelism` counts them,
    /// a quota of CPU included), and no more than half its memory holds at
    /// [`Limits::address_space_bytes`] each: half, so that the server and the page cache
    /// keep the rest. The memory is what the kernel reports, not a container's limit
    /// (the compose file sets none); off Linux it is not read, and the cores decide.
    ///
    /// # Panics
    ///
    /// If the thread that starts the children cannot be started, as
    /// `std::thread::spawn` panics.
    #[must_use]
    pub fn new(command: ChildCommand, limits: Limits) -> Self {
        let max_children = children_this_host_holds(&limits);
        Self::with_capacity(command, limits, max_children, max_children.get() * 2)
    }

    /// An extractor that starts `command` within `limits`, with at most `max_children`
    /// children at once and `max_waiting` calls waiting for one of them to end.
    ///
    /// # Panics
    ///
    /// If the thread that starts the children cannot be started, as
    /// `std::thread::spawn` panics.
    #[must_use]
    pub fn with_capacity(
        command: ChildCommand,
        limits: Limits,
        max_children: NonZeroUsize,
        max_waiting: usize,
    ) -> Self {
        Self {
            command,
            limits,
            max_children,
            max_waiting,
            children: Arc::new(Semaphore::new(max_children.get())),
            waiting: AtomicUsize::new(0),
            starter: Starter::start().expect("the thread that starts the children"),
        }
    }

    /// Reads the text of `pdf`, page by page, in a child: at once if fewer children
    /// than the extractor holds are reading, else when one of them ends. Dropping the
    /// future gives up the wait, or kills the child.
    ///
    /// # Errors
    ///
    /// [`ExtractError::Busy`] if as many calls as the extractor holds already wait, or
    /// if no child ended within [`Limits::wall_time`]. Otherwise it says why there is no
    /// text: the PDF ([`ExtractError::Encrypted`], [`ExtractError::Malformed`],
    /// [`ExtractError::NoTextLayer`]), a limit ([`ExtractError::TooLarge`],
    /// [`ExtractError::TimedOut`], [`ExtractError::Killed`]), the machine
    /// ([`ExtractError::Unavailable`]) or the child ([`ExtractError::Protocol`]).
    pub async fn extract(&self, pdf: Vec<u8>) -> Result<Extraction, ExtractError> {
        parent::check_size(&self.limits, &pdf)?;
        let child = self.wait_for_a_child().await?;
        let command = self.command.clone();
        self.starter.read(command, self.limits, pdf, child).await
    }

    /// What confines the children on this host: a child takes every step it takes
    /// before it reads, and says what held, as a reading does. A server asks once, as
    /// it starts, to say so.
    ///
    /// # Errors
    ///
    /// As [`Extractor::extract`]: [`ExtractError::Unavailable`] if the child could not
    /// confine itself, and refuses every PDF on this host;
    /// [`ExtractError::Killed`] if it died of it (its filter of system calls is wrong
    /// for this host).
    pub async fn confinement(&self) -> Result<Confinement, ExtractError> {
        let child = self.wait_for_a_child().await?;
        let mut command = self.command.clone();
        command.args.push(CONFINEMENT_ARGUMENT.into());
        let report = self
            .starter
            .read(command, self.limits, Vec::new(), child)
            .await?;
        let text = report.pages().first().map(PageText::text);
        text.and_then(Confinement::of_report)
            .ok_or(ExtractError::Protocol(ProtocolError::Garbled(
                "it did not say what confines it",
            )))
    }

    /// The right to start a child: at once, or after waiting behind fewer than
    /// `max_waiting` others for at most the wall time.
    async fn wait_for_a_child(&self) -> Result<OwnedSemaphorePermit, ExtractError> {
        if let Ok(child) = Arc::clone(&self.children).try_acquire_owned() {
            return Ok(child);
        }
        let _waiting = Waiting::join(&self.waiting, self.max_waiting).ok_or_else(|| self.busy())?;
        let acquire = Arc::clone(&self.children).acquire_owned();
        match tokio::time::timeout(self.limits.wall_time, acquire).await {
            Ok(Ok(child)) => Ok(child),
            // The semaphore is never closed; a wait past the wall time is a busy reader.
            Ok(Err(_)) | Err(_) => Err(self.busy()),
        }
    }

    fn busy(&self) -> ExtractError {
        ExtractError::Busy {
            max_children: self.max_children,
        }
    }
}

/// A call counted among those waiting, until it is dropped.
struct Waiting<'count>(&'count AtomicUsize);

impl<'count> Waiting<'count> {
    /// Counts a call among those waiting, if fewer than `max` are. A call turned away
    /// leaves the count as it was: it never stands in the way of one that would fit.
    fn join(count: &'count AtomicUsize, max: usize) -> Option<Self> {
        count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |waiting| {
                (waiting < max).then_some(waiting + 1)
            })
            .ok()
            .map(|_| Self(count))
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The thread that starts the children of an extractor and speaks with them, on a
/// runtime of its own; it ends when the extractor is dropped, and its children with it.
#[derive(Debug)]
struct Starter {
    runtime: tokio::runtime::Handle,
    /// Dropped with the extractor: the thread then ends.
    _stop: oneshot::Sender<()>,
}

impl Starter {
    /// Starts the thread, and its runtime.
    fn start() -> io::Result<Self> {
        let (started, runtime) = std::sync::mpsc::sync_channel(1);
        let (stop, stopped) = oneshot::channel::<()>();
        std::thread::Builder::new()
            .name("pdf-text-children".to_owned())
            .spawn(move || {
                let built = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match built {
                    Ok(runtime) => {
                        // The caller waits for it; if it is gone, nobody needs the thread.
                        if started.send(Ok(runtime.handle().clone())).is_ok() {
                            runtime.block_on(async {
                                // An error is the extractor dropped: the end, as well.
                                let _stopped = stopped.await;
                            });
                        }
                    }
                    Err(error) => drop(started.send(Err(error))),
                }
            })?;
        let runtime = runtime
            .recv()
            .map_err(|_| io::Error::other("the thread that starts the children ended"))??;
        Ok(Self {
            runtime,
            _stop: stop,
        })
    }

    /// Reads `pdf` in a child `command` starts within `limits`, started on this thread;
    /// `child`, the right to start it, is given back when the child has ended.
    async fn read(
        &self,
        command: ChildCommand,
        limits: Limits,
        pdf: Vec<u8>,
        child: OwnedSemaphorePermit,
    ) -> Result<Extraction, ExtractError> {
        let mut reading = Aborted(self.runtime.spawn(async move {
            let read = parent::read(&command, &limits, &pdf).await;
            drop(child);
            read
        }));
        match (&mut reading.0).await {
            Ok(read) => read,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            // Only the extractor's end cancels it, and the extractor is borrowed here.
            Err(_cancelled) => Err(ExtractError::Unavailable(io::Error::other(
                "the thread that starts the children ended",
            ))),
        }
    }
}

/// A task of the starter's that is aborted when it is dropped: the reading's future,
/// dropped, kills its child.
struct Aborted<T>(JoinHandle<T>);

impl<T> Drop for Aborted<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// As many children as the host has cores, and as half its memory holds at the address
/// space of each; one at least.
fn children_this_host_holds(limits: &Limits) -> NonZeroUsize {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let by_memory = host_memory_bytes().map_or(cores, |memory| {
        usize::try_from(memory / 2 / limits.address_space_bytes).unwrap_or(usize::MAX)
    });
    NonZeroUsize::new(cores.min(by_memory)).unwrap_or(NonZeroUsize::MIN)
}

/// The memory of the host, as the kernel reports it.
#[cfg(target_os = "linux")]
fn host_memory_bytes() -> Option<u64> {
    let info = rustix::system::sysinfo();
    // Units of `mem_unit` bytes, counted in a `c_ulong`: as wide as a pointer.
    u64::try_from(u128::from(info.totalram) * u128::from(info.mem_unit)).ok()
}

/// Not read off Linux.
#[cfg(not(target_os = "linux"))]
fn host_memory_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests;
