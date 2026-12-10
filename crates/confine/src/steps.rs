//! What the child shuts itself out of, besides the limits of its resources
//! ([`crate::rlimit`]): the descriptors it was left, life after the server, files, the
//! network, the metadata of files and other processes. The child takes the steps in
//! the order [`crate::Steps`] gives, each before what it guards against could happen.
//!
//! Linux only. Elsewhere the steps do nothing and the child is held to the limits of
//! its resources alone.

use std::io;

#[cfg(target_os = "linux")]
use landlock::{
    ABI, Access, AccessFs, AccessNet, LandlockStatus, RestrictionStatus, Ruleset, RulesetAttr,
    RulesetError, RulesetStatus, Scope,
};

/// Closes every descriptor above 2. Whatever was left open without close-on-exec by the
/// server, or by whoever started the server (a socket, a file, a pipe to another child),
/// is not the child's to read or write.
///
/// # Errors
///
/// Fails on a kernel older than 5.9, which has no `close_range`.
#[cfg(target_os = "linux")]
pub(crate) fn close_inherited() -> io::Result<()> {
    // SAFETY: `close_range` takes three integers and touches no memory of this process.
    // The descriptors it closes have no owner here: `Steps::begin`, the only caller, is
    // called by the children's own entries (`run_if_child` and `run_if_probe` of the
    // readers' crates) first in `main`, before anything opens a file (their doc and
    // `Steps::begin`'s say so), so every descriptor above 2 is one the process was
    // started with, and no `File`, `OwnedFd` or other owner holds it.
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
/// that thread ends, and a parent starts its children on a thread of its own that lasts
/// as long as it ([`crate::Starter`]).
///
/// # Errors
///
/// Fails if the kernel refuses it.
#[cfg(target_os = "linux")]
pub(crate) fn die_with_parent() -> io::Result<()> {
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::Kill))?;
    Ok(())
}

/// The score a child adds to its own for the kernel's out-of-memory killer: the most
/// there is. Where the host or the server's cgroup runs out of memory, the killer takes
/// a reader's child, which holds a tenant's file, before the server.
pub const OOM_SCORE_ADJ: i32 = 1000;

/// Part of step 3: raises this process's `oom_score_adj` to [`OOM_SCORE_ADJ`] (any
/// process may raise its own) and reads back the score that holds.
///
/// # Errors
///
/// Fails if the file cannot be written or read, or holds another score after.
#[cfg(target_os = "linux")]
pub(crate) fn first_to_be_killed() -> io::Result<Option<i32>> {
    let path = "/proc/self/oom_score_adj";
    std::fs::write(path, OOM_SCORE_ADJ.to_string())?;
    let held: i32 = std::fs::read_to_string(path)?
        .trim()
        .parse()
        .map_err(io::Error::other)?;
    if held != OOM_SCORE_ADJ {
        return Err(io::Error::other(format!(
            "the score is {held}, not {OOM_SCORE_ADJ}"
        )));
    }
    Ok(Some(held))
}

/// Whether `parent`, the process that wrote the request, is this process's parent still.
/// If it ended before the death signal was set, this process was handed to another
/// (init, or a subreaper) and would outlive it.
pub(crate) fn is_parent(parent: u32) -> bool {
    std::os::unix::process::parent_id() == parent
}

/// Step 4: no new privileges, then Landlock ([`landlock`]); the ABI of Landlock's that
/// holds, if the kernel has it. Landlock is best effort, a second wall behind the
/// filter ([`filter`]): a kernel without it is no failure.
///
/// # Errors
///
/// Fails if the kernel refuses either: a kernel that has Landlock and will not apply
/// it is a host this crate does not know, and the child does not read there.
#[cfg(target_os = "linux")]
pub(crate) fn shut_out() -> io::Result<Option<u8>> {
    rustix::thread::set_no_new_privs(true)?;
    let status = landlock().map_err(io::Error::other)?;
    Ok(enforced_abi(&status))
}

/// Step 5: the filter of system calls ([`seccomp`]), for good.
///
/// # Errors
///
/// Fails if the kernel refuses it: the child does not read without it.
#[cfg(target_os = "linux")]
pub(crate) fn filter() -> io::Result<()> {
    crate::seccomp::load()
}

/// Handles every right Landlock has over files and TCP, and both of its scopes (the
/// signals and the abstract unix sockets of processes outside), and grants none. The
/// ABI asked for is the newest this crate knows; the kernel's own, if older, is what
/// holds, and none if the kernel has no Landlock.
#[cfg(target_os = "linux")]
fn landlock() -> Result<RestrictionStatus, RulesetError> {
    let newest = ABI::V10;
    Ruleset::default()
        .handle_access(AccessFs::from_all(newest))?
        .handle_access(AccessNet::from_all(newest))?
        .scope(Scope::from_all(newest))?
        .create()?
        .restrict_self()
}

/// The ABI of Landlock's that `status` says holds, if it holds at all.
#[cfg(target_os = "linux")]
fn enforced_abi(status: &RestrictionStatus) -> Option<u8> {
    if status.ruleset == RulesetStatus::NotEnforced {
        return None;
    }
    let LandlockStatus::Available { effective_abi, .. } = status.landlock else {
        return None;
    };
    match effective_abi {
        ABI::V1 => Some(1),
        ABI::V2 => Some(2),
        ABI::V3 => Some(3),
        ABI::V4 => Some(4),
        ABI::V5 => Some(5),
        ABI::V6 => Some(6),
        ABI::V7 => Some(7),
        ABI::V8 => Some(8),
        ABI::V9 => Some(9),
        ABI::V10 => Some(10),
        ABI::Unsupported => None,
        // A newer ABI than this list names: the crate was raised without it.
        _ => Some(11),
    }
}

/// Nothing is closed off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn close_inherited() -> io::Result<()> {
    Ok(())
}

/// No death signal off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn die_with_parent() -> io::Result<()> {
    Ok(())
}

/// No score of an out-of-memory killer off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn first_to_be_killed() -> io::Result<Option<i32>> {
    Ok(None)
}

/// No Landlock off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn shut_out() -> io::Result<Option<u8>> {
    Ok(None)
}

/// No filter off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn filter() -> io::Result<()> {
    Ok(())
}
