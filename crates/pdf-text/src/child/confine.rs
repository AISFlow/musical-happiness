//! What the child shuts itself out of, besides the limits of its resources
//! ([`super::rlimit`]): the descriptors it was left, life after the server, files, the
//! network, the metadata of files and other processes. The child takes the steps in
//! the order [`super::serve`] gives, each before what it guards against could happen.
//!
//! Linux only. Elsewhere the steps do nothing and the child is held to the limits of
//! its resources alone.

#[cfg(target_os = "linux")]
pub(crate) mod seccomp;

use std::io;

#[cfg(target_os = "linux")]
use landlock::{
    ABI, Access, AccessFs, AccessNet, RestrictionStatus, Ruleset, RulesetAttr, RulesetError, Scope,
};

/// Closes every descriptor above 2. Whatever was left open without close-on-exec by the
/// server, or by whoever started the server (a socket, a file, a pipe to another child),
/// is not the child's to read or write.
///
/// # Errors
///
/// Fails on a kernel older than 5.9, which has no `close_range`.
#[cfg(target_os = "linux")]
pub(super) fn close_inherited() -> io::Result<()> {
    // SAFETY: `close_range` takes three integers and touches no memory of this process.
    // The descriptors it closes have no owner here: `run_if_child` and `run_if_probe`,
    // the only callers, run first in `main`, before anything opens a file (their doc
    // says so), so every descriptor above 2 is one the process was started with, and no
    // `File`, `OwnedFd` or other owner holds it.
    let closed = unsafe { libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, 0_u32) };
    if closed == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Has the kernel kill this process (`SIGKILL`) when its parent ends.
///
/// The parent starts the child through std's spawn, not with a `pre_exec` hook that
/// would set the signal between `fork` and `exec`: such a hook runs in the copy of a
/// server of many threads, where only calls safe in a signal handler are sound, and it
/// makes std give up `posix_spawn`. The child sets it on itself instead, and
/// [`is_parent`] closes the window before it.
///
/// The signal follows the thread that spawned the child, not its process: it comes when
/// that thread ends. A thread of tokio's blocking pool ends once it has been idle a
/// while, so the extractor is not to be called from `spawn_blocking`
/// ([`crate::Extractor`]).
///
/// # Errors
///
/// Fails if the kernel refuses it.
#[cfg(target_os = "linux")]
pub(super) fn die_with_parent() -> io::Result<()> {
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::Kill))?;
    Ok(())
}

/// Whether `parent`, the process that wrote the request, is this process's parent still.
/// If it ended before the death signal was set, this process was handed to another
/// (init, or a subreaper) and would outlive it.
pub(super) fn is_parent(parent: u32) -> bool {
    std::os::unix::process::parent_id() == parent
}

/// Shuts this process out of files, the network and other processes, for good: no new
/// privileges, then Landlock ([`landlock`]), then the filter of system calls
/// ([`seccomp`]).
///
/// Landlock is best effort: a kernel without it leaves the files open, and the server
/// says so when it starts ([`crate::Confinement`]). The rest holds or the child does not
/// read.
///
/// # Errors
///
/// Fails if a step fails; Landlock's absence is not a failure.
#[cfg(target_os = "linux")]
pub(super) fn lock_down() -> io::Result<()> {
    rustix::thread::set_no_new_privs(true)?;
    landlock().map_err(io::Error::other)?;
    seccomp::load()
}

/// Handles every right Landlock has over files and TCP, and both of its scopes (the
/// signals and the abstract unix sockets of processes outside), and grants none. The
/// ABI asked for is the newest this crate knows; the kernel's own, if older, is what
/// holds, and none if the kernel has no Landlock.
///
/// # Errors
///
/// Fails if the kernel refuses the rules it has.
#[cfg(target_os = "linux")]
pub(crate) fn landlock() -> Result<RestrictionStatus, RulesetError> {
    let newest = ABI::V10;
    Ruleset::default()
        .handle_access(AccessFs::from_all(newest))?
        .handle_access(AccessNet::from_all(newest))?
        .scope(Scope::from_all(newest))?
        .create()?
        .restrict_self()
}

/// Nothing is closed off Linux.
#[cfg(not(target_os = "linux"))]
pub(super) fn close_inherited() -> io::Result<()> {
    Ok(())
}

/// No death signal off Linux.
#[cfg(not(target_os = "linux"))]
pub(super) fn die_with_parent() -> io::Result<()> {
    Ok(())
}

/// Nothing is shut off Linux.
#[cfg(not(target_os = "linux"))]
pub(super) fn lock_down() -> io::Result<()> {
    Ok(())
}
