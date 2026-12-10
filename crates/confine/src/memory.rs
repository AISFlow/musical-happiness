//! The memory the readers' children may take together: a budget each child reserves its
//! address space from before it is started, and gives back when it has ended, so that
//! the children's limits, summed, fit what the server's container leaves them.
//!
//! The budget is the memory of the server's cgroup (v2 `memory.max`, the least of its
//! own and those above it), else the memory the operator configured, else the host's,
//! less the headroom the server keeps for itself. A child's reservation is its address
//! space ([`crate::Resources::address_space_bytes`]), counted in whole mebibytes: a
//! child that is larger than the whole budget is never started, and one that does not
//! fit beside those reading waits for them until its deadline. Off Linux, where a child's
//! address space is not limited and the memory is not read, nothing is known unless it
//! is configured, and every child is admitted.

use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// A mebibyte: what the budget counts in.
const MIB: u64 = 1024 * 1024;

/// Where the memory a budget is taken from was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemorySource {
    /// The cgroup (v2) of the server: the least `memory.max` of its own and those above
    /// it, or the configured memory if that is less.
    Cgroup,
    /// The configured memory: no cgroup sets one.
    Configured,
    /// The host's memory, as the kernel reports it: neither a cgroup nor the operator
    /// sets one.
    Host,
    /// None is known: the children are admitted by their number alone.
    Unknown,
}

/// The memory the children of the readers may take together, shared by every reader of
/// a server: each child reserves its address space from it before it is started
/// ([`MemoryBudget::reserve`]).
#[derive(Debug, Clone)]
pub struct MemoryBudget {
    /// The whole budget in mebibytes, and what is free of it; `None` for no budget.
    mebibytes: Option<(u64, Arc<Semaphore>)>,
    source: MemorySource,
}

/// A child's address space, reserved from a [`MemoryBudget`] until this is dropped.
#[derive(Debug)]
#[must_use = "the reservation is given back when it is dropped"]
pub struct MemoryReservation {
    _permit: Option<OwnedSemaphorePermit>,
}

/// Why a child's address space was not reserved: it is not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreserved {
    /// It is larger than the whole budget, and never fits.
    NeverFits {
        /// The address space asked for, in bytes.
        wanted: u64,
        /// The whole budget, in bytes.
        budget: u64,
    },
    /// It did not fit beside the children reading before the deadline.
    Busy,
}

impl MemoryBudget {
    /// A budget of `bytes`, counted in whole mebibytes, read from `source`.
    #[must_use]
    pub fn of_bytes(bytes: u64, source: MemorySource) -> Self {
        let mebibytes = bytes / MIB;
        // A semaphore holds fewer permits than a `usize` counts: past them, as many as it
        // holds (more mebibytes than any machine has).
        let permits = usize::try_from(mebibytes)
            .unwrap_or(usize::MAX)
            .min(Semaphore::MAX_PERMITS);
        let mebibytes = u64::try_from(permits).unwrap_or(u64::MAX);
        Self {
            mebibytes: Some((mebibytes, Arc::new(Semaphore::new(permits)))),
            source,
        }
    }

    /// No budget: every child is admitted, by the number of children alone.
    #[must_use]
    pub fn unbounded() -> Self {
        Self {
            mebibytes: None,
            source: MemorySource::Unknown,
        }
    }

    /// The budget of this host: the memory of the server's cgroup (v2), or `configured`
    /// if it is less or no cgroup sets one, else the host's, less `headroom`; no budget
    /// if none of them is known (off Linux with none configured).
    #[must_use]
    pub fn of_this_host(configured: Option<NonZeroU64>, headroom: u64) -> Self {
        let configured = configured.map(NonZeroU64::get);
        let (memory, source) = match (cgroup_memory(), configured) {
            (Some(cgroup), Some(configured)) => (cgroup.min(configured), MemorySource::Cgroup),
            (Some(cgroup), None) => (cgroup, MemorySource::Cgroup),
            (None, Some(configured)) => (configured, MemorySource::Configured),
            (None, None) => match host_memory() {
                Some(host) => (host, MemorySource::Host),
                None => return Self::unbounded(),
            },
        };
        Self::of_bytes(memory.saturating_sub(headroom), source)
    }

    /// The whole budget in bytes, whole mebibytes; `None` for no budget.
    #[must_use]
    pub fn bytes(&self) -> Option<u64> {
        self.mebibytes
            .as_ref()
            .map(|(mebibytes, _)| mebibytes.saturating_mul(MIB))
    }

    /// Where the memory of the budget was read.
    #[must_use]
    pub fn source(&self) -> MemorySource {
        self.source
    }

    /// How many children of `address_space` bytes the whole budget holds at once:
    /// `None` for no budget.
    #[must_use]
    pub fn children_of(&self, address_space: u64) -> Option<u64> {
        let (mebibytes, _) = self.mebibytes.as_ref()?;
        Some(mebibytes / mebibytes_of(address_space))
    }

    /// Reserves `address_space` bytes for a child: at once if they fit beside the
    /// children reading (even past `deadline`, which the caller looks at before it
    /// starts the child), else when enough of them have ended, until `deadline`.
    /// Dropping the future gives up the wait.
    ///
    /// # Errors
    ///
    /// [`Unreserved::NeverFits`] at once if the child is larger than the whole budget;
    /// [`Unreserved::Busy`] if it did not fit before `deadline`.
    pub async fn reserve(
        &self,
        address_space: u64,
        deadline: Instant,
    ) -> Result<MemoryReservation, Unreserved> {
        let Some((mebibytes, free)) = &self.mebibytes else {
            return Ok(MemoryReservation { _permit: None });
        };
        let wanted = mebibytes_of(address_space);
        let never = Unreserved::NeverFits {
            wanted: address_space,
            budget: mebibytes.saturating_mul(MIB),
        };
        let Some(permits) = u32::try_from(wanted).ok().filter(|_| wanted <= *mebibytes) else {
            return Err(never);
        };
        if let Ok(permit) = Arc::clone(free).try_acquire_many_owned(permits) {
            return Ok(MemoryReservation {
                _permit: Some(permit),
            });
        }
        let acquire = Arc::clone(free).acquire_many_owned(permits);
        match tokio::time::timeout_at(deadline.into(), acquire).await {
            Ok(Ok(permit)) => Ok(MemoryReservation {
                _permit: Some(permit),
            }),
            // The semaphore is never closed: the deadline came first.
            Ok(Err(_)) | Err(_) => Err(Unreserved::Busy),
        }
    }
}

/// The whole mebibytes a child of `address_space` bytes reserves: one at least.
fn mebibytes_of(address_space: u64) -> u64 {
    address_space.div_ceil(MIB).max(1)
}

/// The memory of this process's cgroup (v2), if one sets it.
#[cfg(target_os = "linux")]
fn cgroup_memory() -> Option<u64> {
    let membership = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    cgroup_memory_max(&membership, std::path::Path::new("/sys/fs/cgroup"))
}

/// No cgroup off Linux.
#[cfg(not(target_os = "linux"))]
fn cgroup_memory() -> Option<u64> {
    None
}

/// The least `memory.max` of the cgroup (v2) that `membership` (as `/proc/self/cgroup`
/// has it, `0::/path`) names and of those above it, as the cgroup file system mounted at
/// `root` has them: `None` if none of them sets one (`max`, or no such file). A path that
/// climbs above its namespace's root (`..`) is read at the root alone.
#[cfg(any(test, target_os = "linux"))]
pub(crate) fn cgroup_memory_max(membership: &str, root: &std::path::Path) -> Option<u64> {
    let path = membership
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?
        .trim();
    let path = std::path::Path::new(path);
    let climbs = path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir));
    let mut at = if climbs {
        std::path::Path::new("/")
    } else {
        path
    };
    let mut least: Option<u64> = None;
    loop {
        let file = root
            .join(at.strip_prefix("/").unwrap_or(at))
            .join("memory.max");
        let set = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok());
        if let Some(bytes) = set {
            least = Some(least.map_or(bytes, |least| least.min(bytes)));
        }
        let Some(parent) = at.parent() else {
            return least;
        };
        at = parent;
    }
}

/// The memory of the host, as the kernel reports it.
#[cfg(target_os = "linux")]
fn host_memory() -> Option<u64> {
    let info = rustix::system::sysinfo();
    // Units of `mem_unit` bytes, counted in a `c_ulong`: as wide as a pointer.
    u64::try_from(u128::from(info.totalram) * u128::from(info.mem_unit)).ok()
}

/// Not read off Linux.
#[cfg(not(target_os = "linux"))]
fn host_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests;
