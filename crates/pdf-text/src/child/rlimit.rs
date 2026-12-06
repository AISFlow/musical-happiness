//! The limits the child sets on itself before it reads a byte of the PDF.
//!
//! A process may lower its own limits and not raise them again past the hard limit
//! without a privilege the server does not have, so that the reader, whatever a PDF
//! makes it do, cannot undo them. The parent's wall clock holds whatever happens.

use std::io;

use rustix::process::{Resource, Rlimit};

use crate::wire::ChildLimits;

/// How many files the child may have open: its standard input, output and error, and a
/// few the runtime of the language may open. It opens none of its own.
const OPEN_FILES: u64 = 8;

/// Holds this process to `limits`: its address space (on Linux only: other Unix
/// systems, macOS among them, are not held to it here), its CPU time, no core file, no
/// file it may write to, few open files.
///
/// # Errors
///
/// Fails at the first limit the system refuses; those set before it hold.
pub(super) fn hold(limits: &ChildLimits) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    set(
        Resource::As,
        limits.address_space_bytes.get(),
        limits.address_space_bytes.get(),
    )?;
    let cpu = u64::from(limits.cpu_seconds.get());
    // At the soft limit the kernel sends SIGXCPU, which ends the process; at the hard
    // limit a second later, SIGKILL, should anything have caught the first.
    set(Resource::Cpu, cpu, cpu + 1)?;
    set(Resource::Core, 0, 0)?;
    set(Resource::Fsize, 0, 0)?;
    set(Resource::Nofile, OPEN_FILES, OPEN_FILES)?;
    Ok(())
}

/// Holds this process to no new process or thread: `fork`, `clone` and a thread's
/// spawn fail with `EAGAIN`, since its user has a process already (this one).
///
/// The kernel exempts the root of the first user namespace (uid 0 outside a namespace
/// of its own) and a holder of `CAP_SYS_RESOURCE` or `CAP_SYS_ADMIN`: it holds because
/// the server's image runs as uid 10001 (`docker/fvoci/Dockerfile`) and its service
/// drops every capability (`docker/compose.yaml`).
/// The reader starts no thread: a spawn would fail, and the reading with it.
///
/// # Errors
///
/// Fails if the system refuses the limit.
pub(super) fn no_new_processes() -> io::Result<()> {
    set(Resource::Nproc, 0, 0)
}

/// Sets the soft and the hard limit of a resource.
fn set(resource: Resource, soft: u64, hard: u64) -> io::Result<()> {
    let limit = Rlimit {
        current: Some(soft),
        maximum: Some(hard),
    };
    rustix::process::setrlimit(resource, limit)?;
    Ok(())
}
