//! The filter run by a small interpreter of its four instructions, call by call.

use super::*;

/// The process the filters are built for.
const OWN: u32 = 4242;

/// A call as `seccomp_data` has it.
struct Call {
    number: u32,
    architecture: u32,
    first: u64,
    second: u64,
}

impl Call {
    fn of(number: c_long) -> Self {
        Self {
            number: super::number(number),
            architecture: RUNNING.audit,
            first: 0,
            second: 0,
        }
    }

    fn with_first(self, first: u64) -> Self {
        Self { first, ..self }
    }

    fn with_second(self, second: u64) -> Self {
        Self { second, ..self }
    }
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
                    SECOND_ARGUMENT_LOW => low_half(call.second),
                    other => panic!("no word of seccomp_data at {other}"),
                };
            }
            JUMP_EQUAL | JUMP_AT_LEAST => {
                let taken = if instruction.code == JUMP_EQUAL {
                    accumulator == instruction.k
                } else {
                    accumulator >= instruction.k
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

fn low_half(argument: u64) -> u32 {
    u32::try_from(argument & 0xFFFF_FFFF).expect("32 bits")
}

fn filter() -> Vec<sock_filter> {
    program(&RUNNING, OWN)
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
    assert_eq!(KILL_PROCESS, libc::SECCOMP_RET_KILL_PROCESS, "kill");
    let eperm = u32::try_from(libc::EPERM).expect("EPERM");
    assert_eq!(REFUSE, libc::SECCOMP_RET_ERRNO | eperm, "refuse");
    assert_eq!(ALLOW, libc::SECCOMP_RET_ALLOW, "allow");
    let set_owner = u32::try_from(libc::F_SETOWN).expect("F_SETOWN");
    assert_eq!(F_SETOWN, set_owner, "F_SETOWN");
}

#[test]
fn every_call_of_the_list_is_refused() {
    let filter = filter();
    for &call in RUNNING.refused {
        assert_eq!(verdict(&filter, &Call::of(call)), REFUSE, "call {call}");
    }
}

#[test]
fn a_signal_passes_to_this_process_alone() {
    let filter = filter();
    for &call in RUNNING.own_only {
        let own = Call::of(call).with_first(u64::from(OWN));
        assert_eq!(verdict(&filter, &own), ALLOW, "call {call} to itself");
        // Init, another process, the process group (0) and every process (-1).
        for other in [1, u64::from(OWN) + 1, 0, u64::MAX] {
            let to_other = Call::of(call).with_first(other);
            assert_eq!(
                verdict(&filter, &to_other),
                REFUSE,
                "call {call} to {other}"
            );
        }
    }
}

#[test]
fn the_limits_of_this_process_alone_may_be_set() {
    let filter = filter();
    for &call in RUNNING.own_or_caller {
        for caller in [0, u64::from(OWN)] {
            let own = Call::of(call).with_first(caller);
            assert_eq!(verdict(&filter, &own), ALLOW, "call {call} on {caller}");
        }
        for other in [1, u64::from(OWN) + 1] {
            let to_other = Call::of(call).with_first(other);
            assert_eq!(
                verdict(&filter, &to_other),
                REFUSE,
                "call {call} on {other}"
            );
        }
    }
}

#[test]
fn a_descriptor_gets_no_owner_to_signal() {
    let filter = filter();
    for command in [F_SETOWN, F_SETOWN_EX] {
        let set_owner = Call::of(RUNNING.fcntl).with_second(u64::from(command));
        assert_eq!(verdict(&filter, &set_owner), REFUSE, "fcntl {command}");
    }
    // F_DUPFD, F_GETFD, F_SETFD, F_GETFL, F_SETFL, F_GETOWN, F_DUPFD_CLOEXEC.
    for command in [0_u64, 1, 2, 3, 4, 9, 1030] {
        let other = Call::of(RUNNING.fcntl).with_second(command);
        assert_eq!(verdict(&filter, &other), ALLOW, "fcntl {command}");
    }
}

#[test]
fn the_calls_of_the_reader_pass() {
    let filter = filter();
    let reader = [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_getrandom,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_sigaltstack,
        libc::SYS_openat,
        libc::SYS_newfstatat,
        libc::SYS_prctl,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getppid,
        libc::SYS_fcntl,
        libc::SYS_ioctl,
        libc::SYS_prlimit64,
        libc::SYS_exit_group,
    ];
    for call in reader {
        assert_eq!(verdict(&filter, &Call::of(call)), ALLOW, "call {call}");
    }
}

#[test]
fn a_call_of_another_architecture_kills_the_process() {
    let filter = filter();
    // AUDIT_ARCH_I386 and AUDIT_ARCH_ARM: the compatible calls of either architecture.
    for architecture in [0x4000_0003, 0x4000_0028] {
        let read = Call {
            architecture,
            ..Call::of(libc::SYS_read)
        };
        assert_eq!(verdict(&filter, &read), KILL_PROCESS, "{architecture:#x}");
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn a_call_of_the_x32_abi_is_refused() {
    let filter = filter();
    for call in [libc::SYS_read, libc::SYS_socket] {
        let x32 = Call {
            number: number(call) | 0x4000_0000,
            ..Call::of(call)
        };
        assert_eq!(verdict(&filter, &x32), REFUSE, "x32 call {call}");
    }
}

#[test]
fn no_call_is_listed_twice() {
    let mut calls: Vec<c_long> = RUNNING
        .refused
        .iter()
        .chain(RUNNING.own_only)
        .chain(RUNNING.own_or_caller)
        .chain([&RUNNING.fcntl])
        .copied()
        .collect();
    let listed = calls.len();
    calls.sort_unstable();
    calls.dedup();
    assert_eq!(calls.len(), listed, "a call is listed twice");
}
