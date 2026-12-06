//! The filter of system calls the child loads last, before it reads the PDF. It is
//! built by hand for each architecture the server runs on (`x86_64`; `aarch64` in
//! production), from the numbers of the C library's tables, and loaded with
//! `seccompiler`.
//!
//! It refuses (`EPERM`) what Landlock does not cover, at every ABI of Landlock's and
//! without it:
//!
//! * a socket of any kind: TCP, UDP, unix, netlink. `io_uring` too, whose
//!   `IORING_OP_SOCKET` makes a socket and never passes through this filter;
//! * the metadata of a file it names by its path: its mode (the `chmod` calls), its
//!   owner (`chown`), its extended attributes, its times (`utime`), its attributes
//!   (`file_setattr`), and its length (`truncate`, which Landlock covers from ABI 3);
//! * the reach into another process of its user's, the server first: `ptrace`,
//!   `process_vm_readv` and `_writev`, the `pidfd` calls; a signal to any process but
//!   this one (`kill`, `tkill`, `tgkill`, `rt_sigqueueinfo`, `rt_tgsigqueueinfo`:
//!   `abort` signals itself); the limits of any process but this one (`prlimit64`: a
//!   limit of CPU or of files of 0 would end the server); an owner for a descriptor's
//!   signals (`fcntl`'s `F_SETOWN`, `F_SETOWN_EX`: `SIGIO` on the pipe the server reads
//!   would end it); and its priority, scheduling, CPUs and memory (`setpriority`,
//!   `ioprio_set`, the `sched_set*` calls, `migrate_pages`, `move_pages`).
//!
//! A call of another architecture's (the i386 or arm32 calls a process may make on a
//! kernel that runs both) kills the process: their numbers are not these. On `x86_64` a
//! call of the x32 ABI, whose numbers carry a bit of their own, is refused.

use std::io;

use libc::c_long;
use seccompiler::sock_filter;

/// `BPF_LD | BPF_W | BPF_ABS`: the word of `seccomp_data` at an offset.
const LOAD: u16 = 0x20;
/// `BPF_JMP | BPF_JEQ | BPF_K`: on to `jt` past the next if equal, else `jf` past it.
const JUMP_EQUAL: u16 = 0x15;
/// `BPF_JMP | BPF_JGE | BPF_K`: as [`JUMP_EQUAL`], if at least.
const JUMP_AT_LEAST: u16 = 0x35;
/// `BPF_RET | BPF_K`: the verdict.
const GIVE: u16 = 0x06;

/// `SECCOMP_RET_KILL_PROCESS`.
const KILL_PROCESS: u32 = 0x8000_0000;
/// `SECCOMP_RET_ERRNO | EPERM`: the call fails as an unprivileged one would.
const REFUSE: u32 = 0x0005_0000 | 1;
/// `SECCOMP_RET_ALLOW`.
const ALLOW: u32 = 0x7fff_0000;

/// The offsets in `seccomp_data`: the call's number, the architecture, and the low
/// halves of the first two arguments (both architectures are little-endian). The kernel
/// reads a pid and a command of `fcntl` as 32 bits: their low half.
const NUMBER: u32 = 0;
const ARCHITECTURE: u32 = 4;
const FIRST_ARGUMENT_LOW: u32 = 16;
const SECOND_ARGUMENT_LOW: u32 = 24;

/// The commands of `fcntl` that give a descriptor an owner to signal, the same on
/// every architecture (`asm-generic/fcntl.h`).
const F_SETOWN: u32 = 8;
const F_SETOWN_EX: u32 = 15;

/// Calls newer than the C library's tables, by number: from 424 on, every architecture
/// numbers a new call alike.
const FCHMODAT2: c_long = 452;
const SETXATTRAT: c_long = 463;
const GETXATTRAT: c_long = 464;
const LISTXATTRAT: c_long = 465;
const REMOVEXATTRAT: c_long = 466;
const FILE_SETATTR: c_long = 469;

/// An architecture's numbers.
pub(crate) struct Architecture {
    /// What `seccomp_data.arch` says of its calls (`AUDIT_ARCH_*`, `linux/audit.h`).
    audit: u32,
    /// The bit of another ABI's numbers on the same architecture, if it has one.
    other_abi: Option<u32>,
    /// The calls refused.
    refused: &'static [c_long],
    /// The calls refused unless their first argument is this process.
    own_only: &'static [c_long],
    /// The calls refused unless their first argument is this process or 0, the caller.
    own_or_caller: &'static [c_long],
    /// `fcntl`, refused for [`F_SETOWN`] and [`F_SETOWN_EX`].
    fcntl: c_long,
}

/// `x86_64`'s numbers.
#[cfg(target_arch = "x86_64")]
pub(crate) const RUNNING: Architecture = Architecture {
    // EM_X86_64 (62), 64-bit, little-endian.
    audit: 0xC000_003E,
    // __X32_SYSCALL_BIT.
    other_abi: Some(0x4000_0000),
    refused: &[
        libc::SYS_socket,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_chmod,
        libc::SYS_fchmod,
        libc::SYS_fchmodat,
        FCHMODAT2,
        libc::SYS_chown,
        libc::SYS_fchown,
        libc::SYS_lchown,
        libc::SYS_fchownat,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_getxattr,
        libc::SYS_lgetxattr,
        libc::SYS_fgetxattr,
        libc::SYS_listxattr,
        libc::SYS_llistxattr,
        libc::SYS_flistxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        SETXATTRAT,
        GETXATTRAT,
        LISTXATTRAT,
        REMOVEXATTRAT,
        FILE_SETATTR,
        libc::SYS_utime,
        libc::SYS_utimes,
        libc::SYS_futimesat,
        libc::SYS_utimensat,
        libc::SYS_truncate,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_open,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_setpriority,
        libc::SYS_ioprio_set,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setscheduler,
        libc::SYS_sched_setaffinity,
        libc::SYS_sched_setattr,
        libc::SYS_migrate_pages,
        libc::SYS_move_pages,
    ],
    own_only: &[
        libc::SYS_kill,
        libc::SYS_tkill,
        libc::SYS_tgkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
    ],
    own_or_caller: &[libc::SYS_prlimit64],
    fcntl: libc::SYS_fcntl,
};

/// The number the C library knows `fchmodat2` by on `x86_64` is the one written here.
#[cfg(target_arch = "x86_64")]
const _: () = assert!(FCHMODAT2 == libc::SYS_fchmodat2, "fchmodat2 is 452");

/// `aarch64`'s numbers: the generic table, which has only the `*at` forms of the calls
/// on paths (no `chmod`, `chown`, `lchown`, `utime`, `utimes` or `futimesat`).
#[cfg(target_arch = "aarch64")]
pub(crate) const RUNNING: Architecture = Architecture {
    // EM_AARCH64 (183), 64-bit, little-endian.
    audit: 0xC000_00B7,
    other_abi: None,
    refused: &[
        libc::SYS_socket,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_fchmod,
        libc::SYS_fchmodat,
        FCHMODAT2,
        libc::SYS_fchown,
        libc::SYS_fchownat,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_getxattr,
        libc::SYS_lgetxattr,
        libc::SYS_fgetxattr,
        libc::SYS_listxattr,
        libc::SYS_llistxattr,
        libc::SYS_flistxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        SETXATTRAT,
        GETXATTRAT,
        LISTXATTRAT,
        REMOVEXATTRAT,
        FILE_SETATTR,
        libc::SYS_utimensat,
        libc::SYS_truncate,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_open,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_setpriority,
        libc::SYS_ioprio_set,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setscheduler,
        libc::SYS_sched_setaffinity,
        libc::SYS_sched_setattr,
        libc::SYS_migrate_pages,
        libc::SYS_move_pages,
    ],
    own_only: &[
        libc::SYS_kill,
        libc::SYS_tkill,
        libc::SYS_tgkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
    ],
    own_or_caller: &[libc::SYS_prlimit64],
    fcntl: libc::SYS_fcntl,
};

/// Loads the filter on this thread, for good; it sets no-new-privileges first.
///
/// # Errors
///
/// Fails if the kernel refuses the filter, or if there is none for this architecture.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn load() -> io::Result<()> {
    let program = program(&RUNNING, std::process::id());
    seccompiler::apply_filter(&program).map_err(io::Error::other)
}

/// There is no filter for this architecture: the child does not read without one.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub(crate) fn load() -> io::Result<()> {
    Err(io::Error::other(
        "no filter of system calls is written for this architecture",
    ))
}

/// The filter of `architecture`'s calls for the process `own`.
fn program(architecture: &Architecture, own: u32) -> Vec<sock_filter> {
    let mut program = vec![
        load_word(ARCHITECTURE),
        jump(JUMP_EQUAL, architecture.audit, 1, 0),
        give(KILL_PROCESS),
        load_word(NUMBER),
    ];
    if let Some(bit) = architecture.other_abi {
        program.extend([jump(JUMP_AT_LEAST, bit, 0, 1), give(REFUSE)]);
    }
    for &call in architecture.refused {
        program.extend([jump(JUMP_EQUAL, number(call), 0, 1), give(REFUSE)]);
    }
    for &call in architecture.own_only {
        program.extend([
            jump(JUMP_EQUAL, number(call), 0, 4),
            load_word(FIRST_ARGUMENT_LOW),
            jump(JUMP_EQUAL, own, 1, 0),
            give(REFUSE),
            give(ALLOW),
        ]);
    }
    for &call in architecture.own_or_caller {
        program.extend([
            jump(JUMP_EQUAL, number(call), 0, 5),
            load_word(FIRST_ARGUMENT_LOW),
            jump(JUMP_EQUAL, own, 2, 0),
            jump(JUMP_EQUAL, 0, 1, 0),
            give(REFUSE),
            give(ALLOW),
        ]);
    }
    program.extend([
        jump(JUMP_EQUAL, number(architecture.fcntl), 0, 5),
        load_word(SECOND_ARGUMENT_LOW),
        jump(JUMP_EQUAL, F_SETOWN, 2, 0),
        jump(JUMP_EQUAL, F_SETOWN_EX, 1, 0),
        give(ALLOW),
        give(REFUSE),
    ]);
    program.push(give(ALLOW));
    program
}

/// A call's number as the filter compares it.
fn number(call: c_long) -> u32 {
    u32::try_from(call).expect("a system call's number is a positive 32-bit integer")
}

fn load_word(offset: u32) -> sock_filter {
    sock_filter {
        code: LOAD,
        jt: 0,
        jf: 0,
        k: offset,
    }
}

fn jump(code: u16, value: u32, if_true: u8, if_false: u8) -> sock_filter {
    sock_filter {
        code,
        jt: if_true,
        jf: if_false,
        k: value,
    }
}

fn give(verdict: u32) -> sock_filter {
    sock_filter {
        code: GIVE,
        jt: 0,
        jf: 0,
        k: verdict,
    }
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests;
