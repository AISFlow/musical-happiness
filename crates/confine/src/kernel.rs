//! The kernel's files: every file `fvoci-confine` reads or writes, here and nowhere else
//! in it. `cargo xtask check` holds this: the module is the layer `kernel_files`, the
//! only one of the crate that may name `std::fs::read_to_string` and `std::fs::write`.
//! They reach a closed set of places, each a constant or built here:
//!
//! * `/proc/self/oom_score_adj`, which a child writes and reads back;
//! * `/proc/self/cgroup`, from which the server reads the path of its cgroup (v2);
//! * the `memory.max` of that cgroup and of each one above it, up to `/sys/fs/cgroup`,
//!   built only from that root and the path the kernel gave, and only when that path
//!   is absolute and made of plain names (no `..`, `.` or empty name);
//! * `/proc/self/exe`, whose presence says what executable a child is started from.

use std::io;
use std::path::{Path, PathBuf};

/// The score of this process for the out-of-memory killer.
#[cfg(target_os = "linux")]
const OOM_SCORE_ADJ: &str = "/proc/self/oom_score_adj";

/// The cgroups this process is in, one line a hierarchy (`0::/path` for v2).
#[cfg(target_os = "linux")]
const CGROUP_OF_THIS_PROCESS: &str = "/proc/self/cgroup";

/// Where the cgroup (v2) file system is mounted: the root of every path read below it.
#[cfg(target_os = "linux")]
const CGROUP_ROOT: &str = "/sys/fs/cgroup";

/// The executable this process runs, as the kernel holds it.
const RUNNING_EXECUTABLE: &str = "/proc/self/exe";

/// Writes `score` to this process's `oom_score_adj`, and reads back the score that
/// holds.
///
/// # Errors
///
/// If the file cannot be written or read, or holds no number.
#[cfg(target_os = "linux")]
pub(crate) fn set_oom_score_adj(score: i32) -> io::Result<i32> {
    std::fs::write(OOM_SCORE_ADJ, score.to_string())?;
    std::fs::read_to_string(OOM_SCORE_ADJ)?
        .trim()
        .parse()
        .map_err(io::Error::other)
}

/// The least `memory.max` of this process's cgroup (v2) and of those above it: `None`
/// if none of them sets one, or if the kernel's path is refused ([`cgroup_names`]).
#[cfg(target_os = "linux")]
pub(crate) fn cgroup_memory() -> Option<u64> {
    let membership = std::fs::read_to_string(CGROUP_OF_THIS_PROCESS).ok()?;
    least_memory_max(&membership, Path::new(CGROUP_ROOT))
}

/// No cgroup off Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn cgroup_memory() -> Option<u64> {
    None
}

/// The executable this process runs, to start as a child: on Linux the file the server
/// was started from even if another was put at its path since, elsewhere the file at
/// the path the process was started from.
///
/// # Errors
///
/// Returns why the path of the running executable is not known.
pub(crate) fn this_executable() -> io::Result<PathBuf> {
    let running = Path::new(RUNNING_EXECUTABLE);
    if cfg!(target_os = "linux") && running.exists() {
        return Ok(running.to_owned());
    }
    std::env::current_exe()
}

/// The least `memory.max` of the cgroup (v2) that `membership` names (as
/// `/proc/self/cgroup` has it) and of each one above it, in the cgroup file system
/// mounted at `root`: `None` if none of them sets one (`max`, or no such file) or the
/// path is refused. Only the tests give a `root` other than [`CGROUP_ROOT`].
#[cfg(any(test, target_os = "linux"))]
fn least_memory_max(membership: &str, root: &Path) -> Option<u64> {
    let names = cgroup_names(membership)?;
    let mut cgroup = names
        .iter()
        .fold(root.to_path_buf(), |path, name| path.join(name));
    let mut least = memory_max(&cgroup);
    for _ in &names {
        cgroup.pop();
        least = least.into_iter().chain(memory_max(&cgroup)).min();
    }
    least
}

/// The `memory.max` of the cgroup at `cgroup`, if it sets one.
#[cfg(any(test, target_os = "linux"))]
fn memory_max(cgroup: &Path) -> Option<u64> {
    std::fs::read_to_string(cgroup.join("memory.max"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The names of the path of the cgroup (v2) that `membership` gives (`0::/path`), from
/// the root down: `None` where only cgroup v1 is given, and for a path that is not
/// absolute or holds anything but plain names: `..` (a cgroup outside the namespace's
/// root), `.`, an empty name or a NUL.
#[cfg(any(test, target_os = "linux"))]
fn cgroup_names(membership: &str) -> Option<Vec<&str>> {
    let path = membership
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?;
    let below_root = path.strip_prefix('/')?;
    if below_root.is_empty() {
        return Some(Vec::new());
    }
    let names: Vec<&str> = below_root.split('/').collect();
    names
        .iter()
        .all(|name| !matches!(*name, "" | "." | "..") && !name.contains('\0'))
        .then_some(names)
}

#[cfg(test)]
mod tests;
