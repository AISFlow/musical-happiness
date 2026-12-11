//! The extractor: what a server builds once to read PDFs, how many children it lets read
//! at once, and the thread that starts them.

use std::io;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use fvoci_confine::{Confinement, MemoryBudget, MemoryReservation, Starter, Unreserved};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::child::CONFINEMENT_ARGUMENT;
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
/// together; and a child is started only once that much is reserved from the memory the
/// server's readers share ([`Extractor::with_memory`]). A call that finds every child
/// busy, or no room in the memory, waits, behind a bounded number of others and for at
/// most [`Limits::wall_time`]; past either it is [`ExtractError::Busy`]. One larger than
/// the whole of the memory is [`ExtractError::Unavailable`] at once.
///
/// The children are started on a thread of the extractor's own, which lasts as long as
/// it ([`Starter`]): a child ends when the thread that started it ends (the death signal
/// that ends it with the server, `PR_SET_PDEATHSIG`, follows the thread, not the
/// process), and a thread of a runtime's blocking pool ends once it has been idle a
/// while. So the extractor may be called from any thread.
#[derive(Debug)]
pub struct Extractor {
    command: ChildCommand,
    limits: Limits,
    max_children: NonZeroUsize,
    max_waiting: usize,
    children: Arc<Semaphore>,
    memory: MemoryBudget,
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
            memory: MemoryBudget::unbounded(),
            waiting: AtomicUsize::new(0),
            starter: Starter::start("pdf-text-children")
                .expect("the thread that starts the children"),
        }
    }

    /// The extractor whose children reserve their address space from `memory`, the
    /// budget the server's readers share, before each is started.
    #[must_use]
    pub fn with_memory(mut self, memory: MemoryBudget) -> Self {
        self.memory = memory;
        self
    }

    /// Reads the text of `pdf`, page by page, in a child: at once if fewer children
    /// than the extractor holds are reading and its memory fits, else when enough of
    /// them end. Dropping the future gives up the wait, or kills the child.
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
        self.read(command, pdf, child).await
    }

    /// The address space of a child, reserved from the extractor's memory, within the
    /// wall time from `asked`.
    async fn reserve(&self, asked: Instant) -> Result<MemoryReservation, ExtractError> {
        let address_space = self.limits.address_space_bytes.get();
        let deadline = asked + self.limits.wall_time;
        self.memory
            .reserve(address_space, deadline)
            .await
            .map_err(|unreserved| match unreserved {
                Unreserved::Busy => self.busy(),
                Unreserved::NeverFits { wanted, budget } => {
                    ExtractError::Unavailable(io::Error::other(format!(
                        "a child of {wanted} bytes of address space never fits in the \
                         {budget} bytes the readers' children may take together"
                    )))
                }
            })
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
        let report = self.read(command, Vec::new(), child).await?;
        let text = report.pages().first().map(PageText::text);
        text.and_then(Confinement::of_report)
            .ok_or(ExtractError::Protocol(ProtocolError::Garbled(
                "it did not say what confines it",
            )))
    }

    /// The right to start a child: a place among the children and its memory, at once,
    /// or after waiting behind fewer than `max_waiting` others for at most the wall time.
    async fn wait_for_a_child(&self) -> Result<Admitted, ExtractError> {
        let asked = Instant::now();
        if let Ok(child) = Arc::clone(&self.children).try_acquire_owned() {
            return Ok((child, self.reserve(asked).await?));
        }
        let _waiting = Waiting::join(&self.waiting, self.max_waiting).ok_or_else(|| self.busy())?;
        let acquire = Arc::clone(&self.children).acquire_owned();
        // The semaphore is never closed; a wait past the wall time is a busy reader.
        let Ok(Ok(child)) = tokio::time::timeout(self.limits.wall_time, acquire).await else {
            return Err(self.busy());
        };
        Ok((child, self.reserve(asked).await?))
    }

    fn busy(&self) -> ExtractError {
        ExtractError::Busy {
            max_children: self.max_children,
        }
    }

    /// Reads `pdf` in a child `command` starts, started on the starter's thread;
    /// `child`, the right to start it, is given back when the child has ended.
    async fn read(
        &self,
        command: ChildCommand,
        pdf: Vec<u8>,
        child: Admitted,
    ) -> Result<Extraction, ExtractError> {
        let limits = self.limits;
        let reading = async move {
            let read = parent::read(&command, &limits, &pdf).await;
            drop(child);
            read
        };
        // Only the extractor's end ends the starter, and the extractor is borrowed here.
        self.starter.run(reading).await.unwrap_or_else(|_ended| {
            Err(ExtractError::Unavailable(io::Error::other(
                "the thread that starts the children ended",
            )))
        })
    }
}

/// A place among the children and the memory of a child, held until it has ended.
type Admitted = (OwnedSemaphorePermit, MemoryReservation);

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
