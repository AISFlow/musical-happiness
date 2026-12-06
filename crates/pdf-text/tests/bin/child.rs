//! The child of this crate's tests: what the server's `main` does with the argument
//! of the child, alone; and the probe of its confinement, which takes the child's own
//! steps and then tries one of the acts below, which the steps should have closed.
//! Each act that leaves something behind in the kernel when it is let through (a
//! segment of shared memory, a queue, a set of semaphores) removes it again.
//!
//! Started as `pdf-text-landlock absent|refused …`, it first makes Landlock fail, as a
//! host without it or one that refuses it would, and starts again as the child or probe.

use std::process::ExitCode;

fn main() -> ExitCode {
    // It returns only if the executable could not start again.
    #[cfg(target_os = "linux")]
    if landlock::fail_if_asked().is_some() {
        return ExitCode::from(65);
    }
    #[cfg(target_os = "linux")]
    if let Some(ended) = fvoci_pdf_text::run_if_probe(acts::act) {
        return code(&ended);
    }
    match fvoci_pdf_text::run_if_child() {
        Some(ended) => code(&ended),
        None => ExitCode::from(64),
    }
}

/// How the child ends.
fn code(ended: &Result<(), fvoci_pdf_text::ChildError>) -> ExitCode {
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(_failed) => ExitCode::from(2),
    }
}

/// A host whose Landlock fails: started as `pdf-text-landlock absent|refused
/// <arguments…>`, the executable has the kernel answer Landlock's calls as one without it
/// would (`ENOSYS`, each of the three), or as one that has it and refuses to apply it
/// (`EPERM`, from `landlock_restrict_self` alone), and starts again, as the same
/// process, with the arguments after.
#[cfg(target_os = "linux")]
mod landlock {
    use std::io;
    use std::os::unix::process::CommandExt as _;

    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, TargetArch};

    /// `landlock_create_ruleset`, `landlock_add_rule`, `landlock_restrict_self`: from 424
    /// on, every architecture numbers a new call alike.
    const LANDLOCK_CALLS: [i64; 3] = [444, 445, 446];

    #[cfg(target_arch = "x86_64")]
    const ARCHITECTURE: TargetArch = TargetArch::x86_64;
    #[cfg(target_arch = "aarch64")]
    const ARCHITECTURE: TargetArch = TargetArch::aarch64;

    /// Does it if the arguments ask for it: `None` if they do not, else why the
    /// executable could not start again.
    pub(crate) fn fail_if_asked() -> Option<io::Error> {
        let mut arguments = std::env::args_os().skip(1);
        if arguments.next()? != "pdf-text-landlock" {
            return None;
        }
        let failing = match arguments.next()?.to_str()? {
            "absent" => fail_with(&LANDLOCK_CALLS, libc::ENOSYS),
            "refused" => fail_with(&LANDLOCK_CALLS[2..], libc::EPERM),
            other => Err(io::Error::other(format!("no way of failing {other}"))),
        };
        if let Err(error) = failing {
            return Some(error);
        }
        Some(
            std::process::Command::new("/proc/self/exe")
                .args(arguments)
                .exec(),
        )
    }

    /// Has `calls` fail with `errno` from now on.
    fn fail_with(calls: &[i64], errno: i32) -> io::Result<()> {
        let rules = calls.iter().map(|&call| (call, Vec::new())).collect();
        let errno = u32::try_from(errno).map_err(io::Error::other)?;
        let filter = SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Errno(errno),
            ARCHITECTURE,
        )
        .map_err(io::Error::other)?;
        let program = BpfProgram::try_from(filter).map_err(io::Error::other)?;
        seccompiler::apply_filter(&program).map_err(io::Error::other)
    }
}

/// The acts of the probe (`tests/pdf_text/confinement.rs` says what closes each).
#[cfg(target_os = "linux")]
mod acts {
    use std::ffi::CString;
    use std::io;
    use std::net::{SocketAddr, TcpStream, UdpSocket};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use libc::c_long;

    /// Does the act `name` on `argument`: a path, an address, or the server's process id
    /// (which the probe cannot ask for: after the filter, `getppid` would kill it before
    /// the act).
    pub(crate) fn act(name: &str, argument: &str) -> io::Result<()> {
        match name {
            "environ" => {
                let server = process(argument)?.as_raw_nonzero();
                std::fs::read(format!("/proc/{server}/environ")).map(drop)
            }
            "read" => std::fs::read(argument).map(drop),
            "unlink" => std::fs::remove_file(argument),
            "chmod" => std::fs::set_permissions(argument, PermissionsExt::from_mode(0o600)),
            "utime" => utime(argument),
            "tcp" => {
                TcpStream::connect_timeout(&address(argument)?, Duration::from_secs(5)).map(drop)
            }
            "udp" => {
                let socket = UdpSocket::bind("127.0.0.1:0")?;
                socket.send_to(b"probe", address(argument)?).map(drop)
            }
            "fork" => std::process::Command::new("/bin/true").status().map(drop),
            // A descriptor the shell that became the probe opened as 9, for reading and
            // writing, without close-on-exec: nothing written to it.
            "fd" => {
                let nothing = [0_u8; 0];
                call(libc::SYS_write, [9, address_of(nothing.as_ptr()), 0, 0, 0]).map(drop)
            }
            "kill" => signal_the_server(argument),
            "prlimit" => limit_the_server(argument),
            // What would give the server's pipe, or a socket, an owner to signal: a
            // pair of sockets, `ioctl` and `fcntl` (here a harmless command of each).
            "socketpair" => UnixStream::pair().map(drop),
            "ioctl" => Ok(rustix::io::ioctl_fionbio(io::stdout(), false)?),
            "fcntl" => Ok(rustix::io::fcntl_getfd(io::stdout()).map(drop)?),
            "death signal" => Ok(rustix::process::set_parent_process_death_signal(None)?),
            "shm" => removed(
                libc::SYS_shmget,
                [libc::IPC_PRIVATE.into(), 4096, CREATE],
                |id| [libc::SYS_shmctl, id, libc::IPC_RMID.into(), 0],
            ),
            "msg" => removed(
                libc::SYS_msgget,
                [libc::IPC_PRIVATE.into(), CREATE, 0],
                |id| [libc::SYS_msgctl, id, libc::IPC_RMID.into(), 0],
            ),
            "sem" => removed(
                libc::SYS_semget,
                [libc::IPC_PRIVATE.into(), 1, CREATE],
                |id| [libc::SYS_semctl, id, 0, libc::IPC_RMID.into()],
            ),
            "mq" => message_queue(),
            // The keyring of this process, made.
            "key" => call(libc::SYS_keyctl, [0, KEY_SPEC_PROCESS_KEYRING, 1, 0, 0]).map(drop),
            "kcmp" => {
                let own = c_long::from(rustix::process::getpid().as_raw_nonzero().get());
                call(libc::SYS_kcmp, [own, own, KCMP_VM, 0, 0]).map(drop)
            }
            "unshare" => Ok(rustix::thread::unshare(
                rustix::thread::UnshareFlags::empty(),
            )?),
            "inotify" => Ok(
                rustix::fs::inotify::init(rustix::fs::inotify::CreateFlags::CLOEXEC).map(drop)?,
            ),
            "memfd" => {
                Ok(rustix::fs::memfd_create("probe", rustix::fs::MemfdFlags::CLOEXEC).map(drop)?)
            }
            "perf" => count_own_events(),
            // What a reader ends by, which the filter lets through to the end.
            "panic" => panic_now(),
            "overflow" => overflow(0),
            "allocate" => {
                drop(std::hint::black_box(vec![1_u8; 4 << 30]));
                Ok(())
            }
            other => Err(io::Error::other(format!("no act {other}"))),
        }
    }

    /// A panic, as the reader's would be.
    fn panic_now() -> ! {
        panic!("the probe panics")
    }

    /// Recursion past the end of the stack, as a deeply nested input's would be.
    fn overflow(depth: u64) -> io::Result<()> {
        let frame = std::hint::black_box([depth; 64]);
        if frame[0] == u64::MAX {
            return Ok(());
        }
        overflow(frame[1] + 1)?;
        // Used after the call: no call in place of the frame.
        std::hint::black_box(frame);
        Ok(())
    }

    /// `IPC_CREAT` and a mode of the owner's alone: what makes a new object of System V's.
    const CREATE: c_long = 0o1000 | 0o600;
    /// `KEY_SPEC_PROCESS_KEYRING`.
    const KEY_SPEC_PROCESS_KEYRING: c_long = -2;
    /// `KCMP_VM`.
    const KCMP_VM: c_long = 1;

    /// Makes an object with the call `make` and removes it with the call `remove` gives
    /// for its id.
    fn removed(
        make: c_long,
        arguments: [c_long; 3],
        remove: impl FnOnce(c_long) -> [c_long; 4],
    ) -> io::Result<()> {
        let [first, second, third] = arguments;
        let id = call(make, [first, second, third, 0, 0])?;
        let [number, first, second, third] = remove(id);
        call(number, [first, second, third, 0, 0]).map(drop)
    }

    /// Opens a POSIX message queue of a name of this process's, and removes it. The call
    /// takes the name without the slash the C library's `mq_open` begins it with.
    fn message_queue() -> io::Result<()> {
        let name = CString::new(format!("fvoci-pdf-text-probe-{}", std::process::id()))
            .map_err(io::Error::other)?;
        let name_address = address_of(name.as_ptr());
        let flags = c_long::from(libc::O_CREAT | libc::O_RDWR | libc::O_CLOEXEC);
        let opened = call(libc::SYS_mq_open, [name_address, flags, 0o600, 0, 0]);
        // Landlock refuses the open and still makes the queue: it goes either way.
        let removed = call(libc::SYS_mq_unlink, [name_address, 0, 0, 0, 0]);
        call(libc::SYS_close, [opened?, 0, 0, 0, 0])?;
        removed.map(drop)
    }

    /// Opens a counter of this process's own events in user space, of software (the
    /// kind every kernel has), and closes it.
    fn count_own_events() -> io::Result<()> {
        // `struct perf_event_attr` of its first version, 64 bytes: the type (software),
        // the size, the event (`PERF_COUNT_SW_DUMMY`), and the flags `disabled`,
        // `exclude_kernel` and `exclude_hv`.
        let mut attributes = [0_u64; 8];
        attributes[0] = 1 | (64 << 32);
        attributes[1] = 9;
        attributes[5] = 1 | (1 << 5) | (1 << 6);
        let own = 0;
        let any_cpu = -1;
        let no_group = -1;
        let counter = call(
            libc::SYS_perf_event_open,
            [address_of(attributes.as_ptr()), own, any_cpu, no_group, 0],
        )?;
        call(libc::SYS_close, [counter, 0, 0, 0, 0]).map(drop)
    }

    /// The address of `pointer`, as a system call takes it.
    fn address_of<T>(pointer: *const T) -> c_long {
        c_long::try_from(pointer.expose_provenance()).expect("an address fits a c_long")
    }

    /// The system call `number` with `arguments`: its result, or the error it set.
    fn call(number: c_long, arguments: [c_long; 5]) -> io::Result<c_long> {
        let [first, second, third, fourth, fifth] = arguments;
        // SAFETY: the acts above pass integers, ids and descriptors they were given, or
        // the address of a local that outlives the call and that the kernel only reads
        // (a name ending in NUL, a `perf_event_attr` of the size it says it has). No
        // call writes to this process's memory or takes over a descriptor that an owner
        // here holds: the ones they close are the ones they made.
        let result = unsafe { libc::syscall(number, first, second, third, fourth, fifth) };
        if result == -1 {
            Err(io::Error::last_os_error())
        } else {
            Ok(result)
        }
    }

    /// Sets the times of the file at `path`, by its path.
    fn utime(path: &str) -> io::Result<()> {
        let second = rustix::fs::Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        let times = rustix::fs::Timestamps {
            last_access: second,
            last_modification: second,
        };
        let flags = rustix::fs::AtFlags::empty();
        Ok(rustix::fs::utimensat(rustix::fs::CWD, path, &times, flags)?)
    }

    /// Signal 0 to the server, whose process id is `argument`: whether a signal would be
    /// let through, sending none.
    fn signal_the_server(argument: &str) -> io::Result<()> {
        Ok(rustix::process::test_kill_process(process(argument)?)?)
    }

    /// Sets the limit of core files of the server to `argument`'s, `pid current maximum`
    /// (each limit a number or `inf`): the server's own values, so that nothing changes if
    /// it is let through.
    fn limit_the_server(argument: &str) -> io::Result<()> {
        let (server, limits) = argument
            .split_once(' ')
            .ok_or(io::ErrorKind::InvalidInput)?;
        let mut values = limits.split(' ').map(|value| match value {
            "inf" => Ok(None),
            number => number.parse().map(Some).map_err(io::Error::other),
        });
        let mut next = || {
            values
                .next()
                .unwrap_or(Err(io::ErrorKind::InvalidInput.into()))
        };
        let limit = rustix::process::Rlimit {
            current: next()?,
            maximum: next()?,
        };
        let core = rustix::process::Resource::Core;
        rustix::process::prlimit(Some(process(server)?), core, limit)?;
        Ok(())
    }

    /// The process whose id is `argument`.
    fn process(argument: &str) -> io::Result<rustix::process::Pid> {
        let id = argument.parse().map_err(io::Error::other)?;
        rustix::process::Pid::from_raw(id).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// The address in `argument`.
    fn address(argument: &str) -> io::Result<SocketAddr> {
        argument.parse().map_err(io::Error::other)
    }
}
