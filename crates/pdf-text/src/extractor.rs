//! The extractor: what a server builds once to read PDFs, and how many children it lets
//! read at once.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::error::ExtractError;
use crate::limits::Limits;
use crate::page::Extraction;
use crate::parent::{self, ChildCommand};

/// Reads the text of PDFs, each in a child that [`ChildCommand`] starts and that
/// [`Limits`] holds, with at most [`Extractor::max_children`] children at once.
///
/// A server builds one and shares it. A child's memory is bounded by
/// [`Limits::address_space_bytes`] (on Linux; elsewhere it is not limited), so the
/// children of one extractor take at most `max_children` times that, however many
/// PDFs arrive together. A call that finds every child busy waits for one, behind at
/// most [`Extractor::max_waiting`] others and for at most [`Limits::wall_time`]; past
/// either it is [`ExtractError::Busy`].
///
/// Call it from a task of the runtime, not from `spawn_blocking` nor inside
/// `block_in_place`: the child is started on the calling thread and dies when that
/// thread ends (the death signal that ends it with its parent, `PR_SET_PDEATHSIG`,
/// follows the thread, not the process), and a thread of the blocking pool ends once it
/// has been idle a while: its children would end as [`crate::Death::Signal`] 9.
#[derive(Debug)]
pub struct Extractor {
    command: ChildCommand,
    limits: Limits,
    max_children: NonZeroUsize,
    max_waiting: usize,
    children: Semaphore,
    waiting: AtomicUsize,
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
    #[must_use]
    pub fn new(command: ChildCommand, limits: Limits) -> Self {
        let max_children = children_this_host_holds(&limits);
        Self::with_capacity(command, limits, max_children, max_children.get() * 2)
    }

    /// An extractor that starts `command` within `limits`, with at most `max_children`
    /// children at once and `max_waiting` calls waiting for one of them to end.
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
            children: Semaphore::new(max_children.get()),
            waiting: AtomicUsize::new(0),
        }
    }

    /// The limits each child is held to.
    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The most children reading at once.
    #[must_use]
    pub fn max_children(&self) -> NonZeroUsize {
        self.max_children
    }

    /// The most calls waiting for a child to end.
    #[must_use]
    pub fn max_waiting(&self) -> usize {
        self.max_waiting
    }

    /// Reads the text of `pdf`, page by page, in a child: at once if fewer than
    /// [`Extractor::max_children`] are reading, else when one of them ends. Dropping the
    /// future gives up the wait, or kills the child.
    ///
    /// # Errors
    ///
    /// [`ExtractError::Busy`] if [`Extractor::max_waiting`] calls already wait, or if no
    /// child ended within [`Limits::wall_time`]. Otherwise it says why there is no text:
    /// the PDF ([`ExtractError::Encrypted`], [`ExtractError::Malformed`],
    /// [`ExtractError::NoTextLayer`]), a limit ([`ExtractError::TooLarge`],
    /// [`ExtractError::TimedOut`], [`ExtractError::Killed`]), the machine
    /// ([`ExtractError::Unavailable`]) or the child ([`ExtractError::Protocol`]).
    pub async fn extract(&self, pdf: &[u8]) -> Result<Extraction, ExtractError> {
        parent::check_size(&self.limits, pdf)?;
        let _child = self.wait_for_a_child().await?;
        parent::read(&self.command, &self.limits, pdf).await
    }

    /// Reads the text of `pdf` as [`Extractor::extract`] does if a child may start at
    /// once; it does not wait.
    ///
    /// # Errors
    ///
    /// [`ExtractError::Busy`] if [`Extractor::max_children`] children are reading;
    /// otherwise as [`Extractor::extract`].
    pub async fn try_extract(&self, pdf: &[u8]) -> Result<Extraction, ExtractError> {
        parent::check_size(&self.limits, pdf)?;
        let _child = self.children.try_acquire().map_err(|_| self.busy())?;
        parent::read(&self.command, &self.limits, pdf).await
    }

    /// The right to start a child: at once, or after waiting behind fewer than
    /// `max_waiting` others for at most the wall time.
    async fn wait_for_a_child(&self) -> Result<SemaphorePermit<'_>, ExtractError> {
        if let Ok(child) = self.children.try_acquire() {
            return Ok(child);
        }
        let _waiting = Waiting::join(&self.waiting, self.max_waiting).ok_or_else(|| self.busy())?;
        match tokio::time::timeout(self.limits.wall_time, self.children.acquire()).await {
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
    /// Counts a call among those waiting, if fewer than `max` are.
    fn join(count: &'count AtomicUsize, max: usize) -> Option<Self> {
        let before = count.fetch_add(1, Ordering::AcqRel);
        let waiting = Self(count);
        (before < max).then_some(waiting)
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
