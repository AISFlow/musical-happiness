//! The limits the child sets on itself before it reads a byte of the file.
//!
//! A process may lower its own limits and not raise them again past the hard limit
//! without a privilege the server does not have, so that the reader, whatever a file
//! makes it do, cannot undo them. For the same reason the child cannot raise a hard
//! limit it was left lower than the request asks (a server started under `ulimit`, or a
//! container's): it holds to that one. The parent's wall clock holds whatever happens.

use std::io;

use rustix::process::{Resource, Rlimit};

use crate::Resources;

/// How many files the child may have open: its standard input, output and error, and a
/// few the runtime of the language may open. It opens none of its own.
const OPEN_FILES: u64 = 8;

/// Holds this process to `resources`: its address space (on Linux only: other Unix
/// systems, macOS among them, are not held to it here), its CPU time, no core file, no
/// file it may write to, few open files.
///
/// # Errors
///
/// Fails at the first limit the system refuses; those set before it hold.
pub(crate) fn hold(resources: &Resources) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    set(
        Resource::As,
        resources.address_space_bytes.get(),
        resources.address_space_bytes.get(),
    )?;
    let cpu = u64::from(resources.cpu_seconds.get());
    // At the soft limit the kernel sends SIGXCPU, which ends the process; at the hard
    // limit a second later, SIGKILL, should anything have caught the first. Under a hard
    // limit left lower, a second before it.
    let hard = within_what_was_left(Resource::Cpu, cpu + 1);
    set(Resource::Cpu, cpu.min(hard.saturating_sub(1)).max(1), hard)?;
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
/// A reader starts no thread: a spawn would fail, and the reading with it.
///
/// # Errors
///
/// Fails if the system refuses the limit.
pub(crate) fn no_new_processes() -> io::Result<()> {
    set(Resource::Nproc, 0, 0)
}

/// Sets the soft and the hard limit of a resource, neither above the hard limit this
/// process was left.
fn set(resource: Resource, soft: u64, hard: u64) -> io::Result<()> {
    let hard = within_what_was_left(resource, hard);
    let limit = Rlimit {
        current: Some(soft.min(hard)),
        maximum: Some(hard),
    };
    rustix::process::setrlimit(resource, limit)?;
    Ok(())
}

/// `wanted`, or the hard limit of `resource` this process was left if that is lower.
fn within_what_was_left(resource: Resource, wanted: u64) -> u64 {
    let left = rustix::process::getrlimit(resource).maximum;
    left.map_or(wanted, |left| wanted.min(left))
}
