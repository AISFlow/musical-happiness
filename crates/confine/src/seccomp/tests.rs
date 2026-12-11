//! The filter run by a small interpreter of its four instructions, call by call, for
//! both architectures, whichever this host is.

use libc::c_long;

use super::*;

/// The process the filters are built for.
const OWN: u32 = 4242;

/// Both architectures' calls.
const ARCHITECTURES: [(&str, &Architecture); 2] = [("x86_64", &X86_64), ("aarch64", &AARCH64)];

/// A call as `seccomp_data` has it, with the arguments the filter reads.
struct Call {
    number: u32,
    architecture: u32,
    first: u64,
    third: u64,
}

/// The low half of an argument, as the filter loads it.
fn low_half(argument: u64) -> u32 {
    u32::try_from(argument & 0xFFFF_FFFF).expect("32 bits")
}

/// The high half of an argument, as the filter loads it.
fn high_half(argument: u64) -> u32 {
    u32::try_from(argument >> 32).expect("32 bits")
}

/// What the filter gives `call`, as the kernel would run it.
fn verdict(program: &[sock_filter], call: &Call) -> u32 {
    let mut accumulator = 0;
    let mut at = 0;
    loop {
        let instruction = &program[at];
        at += 1;
        match instruction.code {
            LOAD => {
                accumulator = match instruction.k {
                    NUMBER => call.number,
                    ARCHITECTURE => call.architecture,
                    FIRST_ARGUMENT_LOW => low_half(call.first),
                    THIRD_ARGUMENT_LOW => low_half(call.third),
                    THIRD_ARGUMENT_HIGH => high_half(call.third),
                    other => panic!("no word of seccomp_data at {other}"),
                };
            }
            JUMP_EQUAL | JUMP_AT_LEAST | JUMP_ANY_BIT => {
                let taken = match instruction.code {
                    JUMP_EQUAL => accumulator == instruction.k,
                    JUMP_AT_LEAST => accumulator >= instruction.k,
                    _ => accumulator & instruction.k != 0,
                };
                let skip = if taken {
                    instruction.jt
                } else {
                    instruction.jf
                };
                at += usize::from(skip);
            }
            GIVE => return instruction.k,
            other => panic!("not an instruction of the filter: {other:#x}"),
        }
    }
}

/// What the filter of `architecture` gives the call `number` with its first and third
/// arguments.
fn verdict_of(architecture: &Architecture, number: u32, (first, third): (u64, u64)) -> u32 {
    let call = Call {
        number,
        architecture: architecture.audit,
        first,
        third,
    };
    verdict(&program(architecture, OWN), &call)
}

/// First and third arguments of all kinds: each rule lets some through and not others.
fn every_kind() -> Vec<(u64, u64)> {
    let own = u64::from(OWN);
    vec![
        (0, 0),
        (1, 3),
        (2, 7),
        (3, 4),
        (own, 0),
        (own + 1, 1),
        (u64::MAX, u64::MAX),
    ]
}

/// The first and third arguments a rule lets through.
fn passing(rule: Rule) -> Vec<(u64, u64)> {
    let own = u64::from(OWN);
    match rule {
        Rule::Any => every_kind(),
        Rule::Output => vec![(1, 0), (2, 7)],
        Rule::ThisProcess => vec![(own, 0), (own, 9)],
        Rule::OwnLimitsRead => vec![(own, 0), (0, 0)],
        // PROT_NONE, PROT_READ, PROT_WRITE, both, whatever the first.
        Rule::NotExecutable => vec![(0, 0), (9, 1), (0, 2), (u64::MAX, 3)],
    }
}

/// The first and third arguments a rule refuses: another descriptor, process or
/// command; -1 (every process, to `kill`), 0 (the process group); an executable map.
fn failing(rule: Rule) -> Vec<(u64, u64)> {
    let own = u64::from(OWN);
    match rule {
        Rule::Any => vec![],
        Rule::Output => vec![
            (0, 0),
            (3, 0),
            (9, 0),
            (u64::from(u32::MAX), 0),
            (u64::MAX, 0),
        ],
        Rule::ThisProcess => vec![(0, 0), (1, 0), (own + 1, 0), (u64::MAX, 0)],
        // Another process, or a new limit: a pointer in either half.
        Rule::OwnLimitsRead => vec![
            (1, 0),
            (own + 1, 0),
            (u64::MAX, 0),
            (own, 1),
            (0, 9),
            (own, 1 << 32),
            (0, 0x7FFF_0000_1000),
            (own, u64::MAX),
        ],
        Rule::NotExecutable => vec![(0, 4), (0, 5), (0, 7), (0, u64::MAX)],
    }
}

#[test]
fn the_instructions_and_verdicts_are_the_kernels() {
    assert_eq!(
        u32::from(LOAD),
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        "load"
    );
    assert_eq!(
        u32::from(JUMP_EQUAL),
        libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
        "equal"
    );
    assert_eq!(
        u32::from(JUMP_AT_LEAST),
        libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K,
        "at least"
    );
    assert_eq!(u32::from(GIVE), libc::BPF_RET | libc::BPF_K, "return");
    assert_eq!(
        u32::from(JUMP_ANY_BIT),
        libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
        "any bit"
    );
    assert_eq!(KILL_PROCESS, libc::SECCOMP_RET_KILL_PROCESS, "kill");
    assert_eq!(ALLOW, libc::SECCOMP_RET_ALLOW, "allow");
    let executable = u32::try_from(libc::PROT_EXEC).expect("a protection");
    assert_eq!(PROT_EXEC, executable, "PROT_EXEC");
}

#[test]
fn only_the_listed_calls_pass_on_either_architecture() {
    for (name, architecture) in ARCHITECTURES {
        // Every call either table has numbers, and past them.
        for number in (0..=500).chain([1000, 0x3FFF_FFFF]) {
            let listed = architecture
                .allowed
                .iter()
                .find(|call| call.number == number);
            let (pass, fail) = listed.map_or_else(
                || (vec![], every_kind()),
                |call| (passing(call.rule), failing(call.rule)),
            );
            for arguments in pass {
                let given = verdict_of(architecture, number, arguments);
                assert_eq!(given, ALLOW, "{name} call {number} with {arguments:?}");
            }
            for arguments in fail {
                let given = verdict_of(architecture, number, arguments);
                assert_eq!(
                    given, KILL_PROCESS,
                    "{name} call {number} with {arguments:?}"
                );
            }
        }
    }
}

#[test]
fn both_architectures_let_the_same_calls_through() {
    // `time` is `x86_64`'s alone: the generic table has no such call.
    let calls = |architecture: &Architecture| -> Vec<(&str, Rule)> {
        architecture
            .allowed
            .iter()
            .filter(|call| call.name != "SYS_time")
            .map(|call| (call.name, call.rule))
            .collect()
    };
    assert_eq!(calls(&X86_64), calls(&AARCH64));
}

#[test]
fn no_call_is_listed_twice() {
    for (name, architecture) in ARCHITECTURES {
        let mut numbers: Vec<u32> = architecture
            .allowed
            .iter()
            .map(|call| call.number)
            .collect();
        let listed = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), listed, "{name}: a call is listed twice");
    }
}

#[test]
fn a_call_of_another_architecture_kills_the_process() {
    // Each other's, AUDIT_ARCH_I386 and AUDIT_ARCH_ARM: the compatible calls of either.
    let others = [X86_64.audit, AARCH64.audit, 0x4000_0003, 0x4000_0028];
    for (name, architecture) in ARCHITECTURES {
        let write = architecture
            .allowed
            .iter()
            .find(|call| call.name == "SYS_write")
            .expect("write is let through");
        for other in others
            .into_iter()
            .filter(|&other| other != architecture.audit)
        {
            let call = Call {
                number: write.number,
                architecture: other,
                first: 1,
                third: 0,
            };
            let given = verdict(&program(architecture, OWN), &call);
            assert_eq!(given, KILL_PROCESS, "{name}: {other:#x}");
        }
    }
}

#[test]
fn a_call_of_the_x32_abi_kills_the_process() {
    for call in X86_64.allowed {
        let x32 = call.number | 0x4000_0000;
        for arguments in passing(call.rule) {
            let given = verdict_of(&X86_64, x32, arguments);
            assert_eq!(given, KILL_PROCESS, "x32 {}", call.name);
        }
    }
}

/// The calls the reviews of the filter found let through when it was a list of calls
/// refused, by this host's numbers: each kills the child whatever its arguments.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn what_reached_past_the_child_kills_it() {
    let calls = [
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_ioctl,
        libc::SYS_fcntl,
        libc::SYS_shmget,
        libc::SYS_shmat,
        libc::SYS_msgget,
        libc::SYS_semget,
        libc::SYS_mq_open,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_keyctl,
        libc::SYS_perf_event_open,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_kcmp,
        libc::SYS_get_robust_list,
        libc::SYS_inotify_init1,
        libc::SYS_fanotify_init,
        libc::SYS_clone,
        libc::SYS_clone3,
        libc::SYS_execve,
        libc::SYS_execveat,
        libc::SYS_memfd_create,
        libc::SYS_userfaultfd,
        libc::SYS_bpf,
        libc::SYS_process_madvise,
        libc::SYS_openat,
        libc::SYS_ptrace,
        libc::SYS_pidfd_open,
        libc::SYS_mprotect,
        libc::SYS_read,
        libc::SYS_prctl,
        libc::SYS_exit,
    ];
    for call in calls {
        let number = u32::try_from(call).expect("a call's number");
        for arguments in every_kind() {
            let given = verdict_of(RUNNING, number, arguments);
            assert_eq!(given, KILL_PROCESS, "call {call} with {arguments:?}");
        }
    }
    let number = |call: c_long| u32::try_from(call).expect("a call's number");
    // No memory to run: `mmap` with `PROT_EXEC` (and `mprotect` above, at all).
    let executable = u64::try_from(libc::PROT_READ | libc::PROT_EXEC).expect("a protection");
    let map = verdict_of(RUNNING, number(libc::SYS_mmap), (0, executable));
    assert_eq!(map, KILL_PROCESS, "PROT_EXEC");
    // A signal or a limit for another process, every process (-1) or the group (0).
    let others = [u64::from(OWN) + 1, u64::MAX, 1];
    for (call, name) in [(libc::SYS_kill, "kill"), (libc::SYS_tgkill, "tgkill")] {
        for other in others.into_iter().chain([0]) {
            let given = verdict_of(RUNNING, number(call), (other, 0));
            assert_eq!(given, KILL_PROCESS, "{name} to {other}");
        }
    }
    for other in others {
        let given = verdict_of(RUNNING, number(libc::SYS_prlimit64), (other, 0));
        assert_eq!(given, KILL_PROCESS, "prlimit64 of {other}");
    }
}

/// `prlimit64` on itself is a read of its limits: with a new limit, on either
/// architecture, it kills the child, as its review's probe raised its soft limit of CPU
/// time after the filter loaded.
#[test]
fn a_child_reads_its_own_limits_and_never_sets_them() {
    let own = u64::from(OWN);
    for (name, architecture) in ARCHITECTURES {
        let prlimit = architecture
            .allowed
            .iter()
            .find(|call| call.name == "SYS_prlimit64")
            .expect("prlimit64 is let through");
        for process in [own, 0] {
            let read = verdict_of(architecture, prlimit.number, (process, 0));
            assert_eq!(read, ALLOW, "{name}: a read of {process}'s limits");
            for new_limit in [0x7FFF_D000_1000, 1 << 32, 8] {
                let set = verdict_of(architecture, prlimit.number, (process, new_limit));
                assert_eq!(
                    set, KILL_PROCESS,
                    "{name}: {process}'s limits set from {new_limit:#x}"
                );
            }
        }
    }
}
