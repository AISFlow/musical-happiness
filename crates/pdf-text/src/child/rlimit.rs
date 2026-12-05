//! The limits the child sets on itself before it reads a byte of the PDF; the only
//! `unsafe` of the crate is the call that sets one.
//!
//! A process may lower its own limits and not raise them again past the hard limit
//! without a privilege the server does not have, so that the reader, whatever a PDF
//! makes it do, cannot undo them. The parent's wall clock holds whatever happens.

use std::io;

use crate::wire::ChildLimits;

/// How many files the child may have open: its standard input, output and error, and a
/// few the runtime of the language may open. It opens none of its own.
const OPEN_FILES: libc::rlim_t = 8;

/// Holds this process to `limits`: its address space (Linux only: macOS does not
/// enforce the limit), its CPU time, no core file, no file it may write to, few open
/// files.
///
/// # Errors
///
/// Fails at the first limit the system refuses; those set before it hold.
pub(super) fn hold(limits: &ChildLimits) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    set(
        libc::RLIMIT_AS,
        limits.address_space_bytes.get(),
        limits.address_space_bytes.get(),
    )?;
    let cpu = libc::rlim_t::from(limits.cpu_seconds.get());
    // At the soft limit the kernel sends SIGXCPU, which ends the process; at the hard
    // limit a second later, SIGKILL, should anything have caught the first.
    set(libc::RLIMIT_CPU, cpu, cpu + 1)?;
    set(libc::RLIMIT_CORE, 0, 0)?;
    set(libc::RLIMIT_FSIZE, 0, 0)?;
    set(libc::RLIMIT_NOFILE, OPEN_FILES, OPEN_FILES)?;
    Ok(())
}

/// Sets the soft and the hard limit of a resource.
fn set(resource: Resource, soft: libc::rlim_t, hard: libc::rlim_t) -> io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: `limit` is a valid `rlimit` that lives across the call, which only reads
    // it; `setrlimit` touches no other memory of this process.
    let result = unsafe { libc::setrlimit(resource, &raw const limit) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The type `setrlimit` takes its resource as in this C library.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
type Resource = libc::__rlimit_resource_t;
/// The type `setrlimit` takes its resource as in this C library.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
type Resource = libc::c_int;
