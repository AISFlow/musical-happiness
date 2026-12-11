//! The filter of system calls the child loads last, before it hands its file to the
//! reader: the calls it lets through, and death (`SIGSYS`, [`crate::Death::ForbiddenCall`])
//! at any other. Once the file is read the child is one thread computing on memory it
//! has (a PDF and its reader; a collection and SQLite on a database in memory, with
//! temporary storage in memory and its randomness seeded before the filter); what it
//! needs of the kernel was measured, and the filter lets that through and nothing else:
//!
//! * memory: `brk`, `mmap` (not executable), `munmap`, `mremap` and `madvise`;
//! * its answer and its last words: `write` to its standard output and error alone;
//! * its end: `exit_group`, and an abort, which is a signal to itself (`getpid`,
//!   `gettid`, and `tgkill` and `kill` to this process alone);
//! * signals, for a panic or an overflow of the stack (`rt_sigprocmask`,
//!   `rt_sigaction`, `rt_sigreturn`, `sigaltstack`), a lock (`futex`, `sched_yield`),
//!   random bytes for a hash table (`getrandom`), and the clock (`clock_gettime`,
//!   `clock_getres`, `gettimeofday`, `time`), which the vDSO answers without a call
//!   where the host's clock allows it, so that no measurement sees them;
//! * its own limits, read and never set (`prlimit64` on this process or the caller,
//!   with no new limit: its third argument null, both of its halves).
//!
//! The set was measured with a tracer (`strace -f` does it) over the calls each child
//! makes after the filter loads: the documents of a corpus read whole, each limit
//! reached (the CPU time, the address space, the text, a deflate bomb), a refusal, a
//! panic, an overflow of the stack, and the tests of each reader's crate, which run
//! every reading in a confined child: a call the list misses kills the child, and fails
//! them. SQLite's child needs no call the PDF reader's does not; its tests read honest
//! collections, SQLite's statistics loaded with the schema, damaged b-trees, and a
//! schema that runs SQLite out of its address space. A new version of a reader, of
//! SQLite, of the standard library or of the C library is measured again.
//!
//! The tables are written by hand for each architecture the server runs on (`x86_64`;
//! `aarch64` in production), the numbers checked against the C library's on each, and
//! the filter is loaded with `seccompiler`. A call of another architecture's (the i386
//! or arm32 calls a process may make on a kernel that runs both), or of the x32 ABI on
//! `x86_64`, kills the process as well.

use std::io;

use seccompiler::sock_filter;

/// `BPF_LD | BPF_W | BPF_ABS`: the word of `seccomp_data` at an offset.
const LOAD: u16 = 0x20;
/// `BPF_JMP | BPF_JEQ | BPF_K`: on to `jt` past the next if equal, else `jf` past it.
const JUMP_EQUAL: u16 = 0x15;
/// `BPF_JMP | BPF_JGE | BPF_K`: as [`JUMP_EQUAL`], if at least.
const JUMP_AT_LEAST: u16 = 0x35;
/// `BPF_JMP | BPF_JSET | BPF_K`: as [`JUMP_EQUAL`], if any of the bits is set.
const JUMP_ANY_BIT: u16 = 0x45;
/// `BPF_RET | BPF_K`: the verdict.
const GIVE: u16 = 0x06;

/// `SECCOMP_RET_KILL_PROCESS`.
const KILL_PROCESS: u32 = 0x8000_0000;
/// `SECCOMP_RET_ALLOW`.
const ALLOW: u32 = 0x7fff_0000;

/// The offsets in `seccomp_data`: the call's number, the architecture, the low half of
/// the first argument and both halves of the third (both architectures are
/// little-endian). The first argument a rule reads is 32 bits to the kernel (a
/// descriptor, a process); of the third, the protection of `mmap` has its every flag in
/// the low half, and the new limit of `prlimit64` is a pointer, null only if both halves
/// are 0.
const NUMBER: u32 = 0;
const ARCHITECTURE: u32 = 4;
const FIRST_ARGUMENT_LOW: u32 = 16;
const THIRD_ARGUMENT_LOW: u32 = 32;
const THIRD_ARGUMENT_HIGH: u32 = 36;

/// The standard output and error.
const STANDARD_OUTPUT: u32 = 1;
const STANDARD_ERROR: u32 = 2;

/// `PROT_EXEC`, the same on every architecture.
const PROT_EXEC: u32 = 4;

/// When the filter lets a call through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// Whatever its arguments.
    Any,
    /// If its first argument is the standard output or error.
    Output,
    /// If its first argument is this process.
    ThisProcess,
    /// If its first argument is this process or 0, the caller, and its third, the new
    /// limit of `prlimit64`, is null: a read of its own limits, never a change.
    OwnLimitsRead,
    /// If its third argument, the protection of a mapping, is not executable.
    NotExecutable,
}

/// A call the filter lets through: its name in the C library's table, its number on
/// the architecture, and its rule.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Allowed {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the tests name the calls they check")
    )]
    pub(crate) name: &'static str,
    pub(crate) number: u32,
    pub(crate) rule: Rule,
}

/// An architecture's calls.
#[derive(Debug)]
pub(crate) struct Architecture {
    /// What `seccomp_data.arch` says of its calls (`AUDIT_ARCH_*`, `linux/audit.h`).
    pub(crate) audit: u32,
    /// The bit of another ABI's numbers on the same architecture, if it has one.
    pub(crate) other_abi: Option<u32>,
    /// The calls let through, the most frequent first.
    pub(crate) allowed: &'static [Allowed],
}

/// The calls let through on an architecture: each by its name in the C library's table,
/// the number the kernel gives it there, and its rule. On that architecture the build
/// checks the number against the C library's.
macro_rules! allowed {
    ($architecture:literal: $($name:ident $number:literal $rule:expr),* $(,)?) => {
        &[$({
            #[cfg(target_arch = $architecture)]
            const _: () = assert!(libc::$name == $number, stringify!($name));
            Allowed { name: stringify!($name), number: $number, rule: $rule }
        }),*]
    };
}

/// `x86_64`'s calls (`arch/x86/entry/syscalls/syscall_64.tbl`).
#[cfg(any(test, target_arch = "x86_64"))]
pub(crate) const X86_64: Architecture = Architecture {
    // EM_X86_64 (62), 64-bit, little-endian.
    audit: 0xC000_003E,
    // __X32_SYSCALL_BIT.
    other_abi: Some(0x4000_0000),
    allowed: allowed!("x86_64":
        SYS_write 1 Rule::Output,
        SYS_brk 12 Rule::Any,
        SYS_mmap 9 Rule::NotExecutable,
        SYS_munmap 11 Rule::Any,
        SYS_mremap 25 Rule::Any,
        SYS_madvise 28 Rule::Any,
        SYS_rt_sigprocmask 14 Rule::Any,
        SYS_rt_sigaction 13 Rule::Any,
        SYS_rt_sigreturn 15 Rule::Any,
        SYS_sigaltstack 131 Rule::Any,
        SYS_getrandom 318 Rule::Any,
        SYS_futex 202 Rule::Any,
        SYS_sched_yield 24 Rule::Any,
        SYS_clock_gettime 228 Rule::Any,
        SYS_clock_getres 229 Rule::Any,
        SYS_gettimeofday 96 Rule::Any,
        SYS_time 201 Rule::Any,
        SYS_getpid 39 Rule::Any,
        SYS_gettid 186 Rule::Any,
        SYS_tgkill 234 Rule::ThisProcess,
        SYS_kill 62 Rule::ThisProcess,
        SYS_prlimit64 302 Rule::OwnLimitsRead,
        SYS_exit_group 231 Rule::Any,
    ),
};

/// `aarch64`'s calls: the generic table (`include/uapi/asm-generic/unistd.h`), the
/// same calls as `x86_64`'s by other numbers, but `time`, which the table has not.
#[cfg(any(test, target_arch = "aarch64"))]
pub(crate) const AARCH64: Architecture = Architecture {
    // EM_AARCH64 (183), 64-bit, little-endian.
    audit: 0xC000_00B7,
    other_abi: None,
    allowed: allowed!("aarch64":
        SYS_write 64 Rule::Output,
        SYS_brk 214 Rule::Any,
        SYS_mmap 222 Rule::NotExecutable,
        SYS_munmap 215 Rule::Any,
        SYS_mremap 216 Rule::Any,
        SYS_madvise 233 Rule::Any,
        SYS_rt_sigprocmask 135 Rule::Any,
        SYS_rt_sigaction 134 Rule::Any,
        SYS_rt_sigreturn 139 Rule::Any,
        SYS_sigaltstack 132 Rule::Any,
        SYS_getrandom 278 Rule::Any,
        SYS_futex 98 Rule::Any,
        SYS_sched_yield 124 Rule::Any,
        SYS_clock_gettime 113 Rule::Any,
        SYS_clock_getres 114 Rule::Any,
        SYS_gettimeofday 169 Rule::Any,
        SYS_getpid 172 Rule::Any,
        SYS_gettid 178 Rule::Any,
        SYS_tgkill 131 Rule::ThisProcess,
        SYS_kill 129 Rule::ThisProcess,
        SYS_prlimit64 261 Rule::OwnLimitsRead,
        SYS_exit_group 94 Rule::Any,
    ),
};

/// The architecture this process runs on.
#[cfg(target_arch = "x86_64")]
const RUNNING: &Architecture = &X86_64;
#[cfg(target_arch = "aarch64")]
const RUNNING: &Architecture = &AARCH64;

/// Loads the filter on this thread, for good; no new privileges must be set first.
///
/// # Errors
///
/// Fails if the kernel refuses the filter, or if there is none for this architecture.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn load() -> io::Result<()> {
    let program = program(RUNNING, std::process::id());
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
        program.extend([jump(JUMP_AT_LEAST, bit, 0, 1), give(KILL_PROCESS)]);
    }
    for call in architecture.allowed {
        program.extend(passes(call, own));
    }
    program.push(give(KILL_PROCESS));
    program
}

/// The instructions that let `call` through by its rule, with the call's number in the
/// accumulator; any other call goes on past them.
fn passes(call: &Allowed, own: u32) -> Vec<sock_filter> {
    // The test of an argument: it ends on to the verdict to let the call through if the
    // argument passes, or one past it, to death, if not.
    let test = match call.rule {
        Rule::Any => return vec![jump(JUMP_EQUAL, call.number, 0, 1), give(ALLOW)],
        Rule::Output => vec![
            load_word(FIRST_ARGUMENT_LOW),
            jump(JUMP_EQUAL, STANDARD_OUTPUT, 1, 0),
            jump(JUMP_EQUAL, STANDARD_ERROR, 0, 1),
        ],
        Rule::ThisProcess => vec![load_word(FIRST_ARGUMENT_LOW), jump(JUMP_EQUAL, own, 0, 1)],
        // The process, then the new limit's halves: any test that fails jumps to death,
        // one past the verdict that lets the call through.
        Rule::OwnLimitsRead => vec![
            load_word(FIRST_ARGUMENT_LOW),
            jump(JUMP_EQUAL, own, 1, 0),
            jump(JUMP_EQUAL, 0, 0, 5),
            load_word(THIRD_ARGUMENT_LOW),
            jump(JUMP_EQUAL, 0, 0, 3),
            load_word(THIRD_ARGUMENT_HIGH),
            jump(JUMP_EQUAL, 0, 0, 1),
        ],
        Rule::NotExecutable => vec![
            load_word(THIRD_ARGUMENT_LOW),
            jump(JUMP_ANY_BIT, PROT_EXEC, 1, 0),
        ],
    };
    let past_it = u8::try_from(test.len() + 2).expect("a test of a few instructions");
    let mut instructions = vec![jump(JUMP_EQUAL, call.number, 0, past_it)];
    instructions.extend(test);
    instructions.extend([give(ALLOW), give(KILL_PROCESS)]);
    instructions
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

#[cfg(test)]
mod tests;
