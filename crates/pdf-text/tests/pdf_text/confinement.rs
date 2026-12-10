//! The child's confinement, act by act. The tests' child confines itself with the
//! server's own steps (`run_if_probe`, the same function as `run_if_child`) and then
//! tries one act the steps should have closed, in three ways: confined, as the server's
//! child is, the filter of system calls kills it at the act (`SIGSYS`); unfiltered
//! (every step but the filter), the step that closes the act before the filter refuses
//! it with its own error: `ENOENT` for a descriptor closed, `EAGAIN` for the limit of
//! processes, `EACCES` or `EPERM` for Landlock; and unconfined (the limits of resources
//! alone), the act is done. An act that only the filter closes is done unfiltered too.
//! Every answer that is not a death says whether the death signal is still set.

use std::ffi::OsString;
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use fvoci_pdf_text::{ChildCommand, Death, ExtractError, Extractor, Limits};

use crate::fixtures::{document, line};

/// The three ways the probe confines itself, from the server's to none.
const MODES: [&str; 3] = ["confined", "unfiltered", "unconfined"];

/// The probe of the tests' child, confined in the way `mode` names, doing `act`.
fn probe(mode: &str, act: &str) -> ChildCommand {
    ChildCommand {
        program: child_path(),
        args: ["pdf-text-probe", mode, act].map(OsString::from).to_vec(),
    }
}

fn child_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fvoci-pdf-text-child"))
}

/// What the probe `command` says of its act on `argument`, or how it died.
async fn outcome(command: ChildCommand, argument: &str) -> String {
    let read = Extractor::new(command, Limits::default())
        .extract(argument.as_bytes().to_vec())
        .await;
    match read {
        Ok(extraction) => extraction.pages()[0].text().to_owned(),
        Err(ExtractError::Killed(death)) => killed(death),
        Err(other) => panic!("the probe neither answered nor died: {other:?}"),
    }
}

/// What the probe says of `act` on `argument` in each of the three ways.
async fn three(act: &str, argument: &str) -> [String; 3] {
    let mut outcomes = MODES.map(|_| String::new());
    for (outcome_of, mode) in outcomes.iter_mut().zip(MODES) {
        *outcome_of = outcome(probe(mode, act), argument).await;
    }
    outcomes
}

/// The probe died of `death`.
fn killed(death: Death) -> String {
    format!("killed: {death:?}")
}

/// Confined: the filter kills the probe at the act.
fn forbidden() -> String {
    killed(Death::ForbiddenCall)
}

/// An act refused with `errno` by a step before the filter.
fn refused(errno: i32) -> String {
    format!("refused {errno}; death signal SIGKILL")
}

/// Unfiltered, an act done: only the filter closes it.
const HELD_DONE: &str = "done; death signal SIGKILL";

/// Unconfined, an act done.
const DONE: &str = "done; death signal none";

/// The ABI of Landlock's that holds the server's children on this host, as one reports
/// it.
async fn landlock_abi() -> Option<u8> {
    let extractor = Extractor::new(crate::child(), Limits::default());
    let confinement = extractor.confinement().await.expect("the confinement");
    assert!(confinement.filtered(), "the filter loads on this host");
    assert_eq!(
        confinement.oom_score_adj(),
        Some(1000),
        "the out-of-memory killer takes the child first"
    );
    confinement.landlock_abi()
}

/// Unfiltered, what Landlock does to an act it handles from `abi` on: refuses it with
/// `errno` if this kernel's ABI has it.
async fn by_landlock(abi: u8, errno: i32) -> String {
    if landlock_abi().await >= Some(abi) {
        refused(errno)
    } else {
        HELD_DONE.to_owned()
    }
}

/// A file of this test and `mode` alone, with some bytes, readable and writable by its
/// owner.
fn scratch_file(name: &str, mode: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "fvoci-pdf-text-confinement-{name}-{mode}-{}",
        std::process::id()
    ));
    std::fs::write(&path, b"outside the child").expect("a scratch file");
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).expect("its mode");
    path
}

/// What the probe says of `act` on a file of its own in each of the three ways, and
/// what `look` sees of the file after, before it is removed.
async fn on_a_file<T>(act: &str, look: impl Fn(&Path) -> T) -> [(String, T); 3] {
    let mut outcomes = Vec::new();
    for mode in MODES {
        let file = scratch_file(act, mode);
        let outcome = outcome(probe(mode, act), file.to_str().expect("UTF-8")).await;
        outcomes.push((outcome, look(&file)));
        let _ = std::fs::remove_file(&file);
    }
    outcomes.try_into().ok().expect("three")
}

/// This process's id: the server's, to the probe it starts.
fn server() -> String {
    std::process::id().to_string()
}

#[tokio::test]
async fn the_child_cannot_read_the_environment_of_the_server() {
    let landlock = by_landlock(1, libc::EACCES).await;
    assert_eq!(
        three("environ", &server()).await,
        [forbidden(), landlock, DONE.into()]
    );
}

#[tokio::test]
async fn the_child_cannot_read_a_file_outside() {
    let landlock = by_landlock(1, libc::EACCES).await;
    let outcomes = on_a_file("read", |_| ()).await;
    assert_eq!(
        outcomes.map(|(outcome, ())| outcome),
        [forbidden(), landlock, DONE.into()]
    );
}

#[tokio::test]
async fn the_child_cannot_remove_a_file() {
    let landlock = by_landlock(1, libc::EACCES).await;
    let kept = landlock != HELD_DONE;
    let outcomes = on_a_file("unlink", Path::exists).await;
    assert_eq!(
        outcomes,
        [(forbidden(), true), (landlock, kept), (DONE.into(), false)]
    );
}

#[tokio::test]
async fn the_child_cannot_change_the_mode_of_a_file() {
    let mode = |file: &Path| file.metadata().expect("its metadata").permissions().mode() & 0o777;
    let outcomes = on_a_file("chmod", mode).await;
    assert_eq!(
        outcomes,
        [
            (forbidden(), 0o644),
            (HELD_DONE.into(), 0o600),
            (DONE.into(), 0o600)
        ]
    );
}

#[tokio::test]
async fn the_child_cannot_change_the_times_of_a_file() {
    // The probe sets the file's time to a second past the epoch.
    let modified = |file: &Path| {
        let time = file
            .metadata()
            .expect("its metadata")
            .modified()
            .expect("a time");
        time == std::time::UNIX_EPOCH + std::time::Duration::from_secs(1)
    };
    let outcomes = on_a_file("utime", modified).await;
    assert_eq!(
        outcomes,
        [
            (forbidden(), false),
            (HELD_DONE.into(), true),
            (DONE.into(), true)
        ]
    );
}

#[tokio::test]
async fn the_child_cannot_connect_over_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = listener.local_addr().expect("its address").to_string();
    let landlock = by_landlock(4, libc::EACCES).await;
    assert_eq!(
        three("tcp", &address).await,
        [forbidden(), landlock, DONE.into()]
    );
}

#[tokio::test]
async fn the_child_cannot_send_over_udp() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let address = socket.local_addr().expect("its address").to_string();
    let outcomes = three("udp", &address).await;
    assert_eq!(outcomes, [forbidden(), HELD_DONE.into(), DONE.into()]);
}

#[tokio::test]
async fn the_child_cannot_start_a_process() {
    let [confined, unfiltered, unconfined] = three("fork", "").await;
    assert_eq!(confined, forbidden());
    // Root is exempt from the limit of processes, and so is a process with
    // `CAP_SYS_RESOURCE` or `CAP_SYS_ADMIN`; the server's image runs as uid 10001, and CI
    // as a user too. The filter holds either way.
    if !rustix::process::getuid().is_root() {
        assert_eq!(unfiltered, refused(libc::EAGAIN));
    }
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_signal_the_server() {
    // Landlock's scope of signals came with its ABI 6.
    let landlock = by_landlock(6, libc::EPERM).await;
    assert_eq!(
        three("kill", &server()).await,
        [forbidden(), landlock, DONE.into()]
    );
}

#[tokio::test]
async fn the_child_cannot_change_the_limits_of_the_server() {
    // This process's own limit of core files, set again: nothing changes if it passes.
    let core = rustix::process::getrlimit(rustix::process::Resource::Core);
    let value =
        |limit: Option<u64>| limit.map_or_else(|| "inf".to_owned(), |limit| limit.to_string());
    let argument = format!(
        "{} {} {}",
        server(),
        value(core.current),
        value(core.maximum)
    );
    let outcomes = three("prlimit", &argument).await;
    assert_eq!(outcomes, [forbidden(), HELD_DONE.into(), DONE.into()]);
}

/// Acts that only the filter of system calls closes: confined, each kills the child;
/// unfiltered and unconfined, it is done.
async fn closed_by_the_filter(acts: &[&str]) {
    let mut outcomes = Vec::new();
    for &act in acts {
        outcomes.push((act, three(act, "").await));
    }
    let expected: Vec<_> = acts
        .iter()
        .map(|&act| (act, [forbidden(), HELD_DONE.into(), DONE.into()]))
        .collect();
    assert_eq!(outcomes, expected, "confined, unfiltered, unconfined");
}

/// Acts that only the filter of system calls closes here, and that a host may refuse
/// of its own (a container's filter refuses `unshare`, `keyctl` and `kcmp` with
/// `EPERM`): confined, each kills the child; unfiltered and unconfined, it is done, or
/// refused alike by the host.
async fn closed_by_the_filter_or_the_host(acts: &[&str]) {
    let done = [forbidden(), HELD_DONE.into(), DONE.into()];
    let refused_by_the_host = [
        forbidden(),
        refused(libc::EPERM),
        format!("refused {}; death signal none", libc::EPERM),
    ];
    for &act in acts {
        let outcomes = three(act, "").await;
        assert!(
            outcomes == done || outcomes == refused_by_the_host,
            "{act}: {outcomes:?}"
        );
    }
}

#[tokio::test]
async fn the_child_cannot_give_a_descriptor_an_owner_to_signal() {
    // The server's pipe, or a socket of a pair, with the server as its owner and
    // `SIGKILL` as its signal, would end the server when it reads: `fcntl` and `ioctl`
    // set both, on any descriptor, whatever Landlock holds.
    closed_by_the_filter(&["socketpair", "ioctl", "fcntl"]).await;
}

#[tokio::test]
async fn the_child_cannot_clear_its_death_signal() {
    // Cleared, it would outlive the server, asleep and holding its memory.
    let outcomes = three("death signal", "").await;
    let cleared = "done; death signal none";
    assert_eq!(outcomes, [forbidden(), cleared.into(), cleared.into()]);
}

#[tokio::test]
async fn the_child_leaves_nothing_in_the_kernel_for_the_next() {
    // Shared memory, a queue of messages, semaphores or a key outlive the child, outside
    // its limits, for the child of the next PDF (another organization's) to read.
    closed_by_the_filter(&["shm", "msg", "sem"]).await;
    closed_by_the_filter_or_the_host(&["key"]).await;
    // Landlock refuses to open a POSIX queue, and the kernel has made it all the same.
    let landlock = by_landlock(1, libc::EACCES).await;
    assert_eq!(three("mq", "").await, [forbidden(), landlock, DONE.into()]);
}

#[tokio::test]
async fn the_child_cannot_reach_past_its_own_calls() {
    // A namespace of its own, the identity of another process's memory, the events of
    // files Landlock lets it name, and memory without a file.
    closed_by_the_filter(&["inotify", "memfd"]).await;
    closed_by_the_filter_or_the_host(&["unshare", "kcmp"]).await;
    // Counting events is a host's choice (`perf_event_paranoid`): wherever the host
    // allows or refuses it, the filter kills the child first.
    let [confined, ..] = three("perf", "").await;
    assert_eq!(confined, forbidden());
}

#[tokio::test]
async fn what_ends_a_reader_ends_the_filtered_child_alike() {
    // A panic, a stack overflown and an allocation past the address space end the child
    // as they would without the filter: the calls they make on the way are let through.
    let mut outcomes = Vec::new();
    for act in ["panic", "overflow", "allocate"] {
        outcomes.push((act, three(act, "").await));
    }
    let expected = [
        ("panic", Death::Panicked),
        ("overflow", Death::Aborted),
        ("allocate", Death::Aborted),
    ]
    .map(|(act, death)| (act, [killed(death), killed(death), killed(death)]));
    assert_eq!(outcomes, expected);
}

#[tokio::test]
async fn the_child_keeps_no_descriptor_it_was_left() {
    // A shell opens 9 without close-on-exec and becomes the probe, which writes nothing
    // to it: confined, the filter kills it (it may write to 1 and 2 alone).
    let left_open = |mode: &str| ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: [
            "-c",
            "exec 9<>/dev/null; exec \"$0\" pdf-text-probe \"$1\" fd",
        ]
        .map(OsString::from)
        .into_iter()
        .chain([child_path().into_os_string(), mode.into()])
        .collect(),
    };
    let mut outcomes = Vec::new();
    for mode in MODES {
        outcomes.push(outcome(left_open(mode), "").await);
    }
    assert_eq!(outcomes, [forbidden(), refused(libc::EBADF), DONE.into()]);
}

#[tokio::test]
async fn a_child_whose_parent_is_not_the_server_ends_without_reading() {
    let pdf = document(&[line(72, 700, "read by the child").into_bytes()]).build();
    let started_by = |script: &str| ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into(), child_path().into_os_string()],
    };
    // The shell becomes the child: its parent is the server.
    let direct = Extractor::new(started_by("exec \"$0\" pdf-text-child"), Limits::default())
        .extract(pdf.clone())
        .await
        .expect("the child's parent wrote the request");
    assert_eq!(crate::texts(&direct), [(1, "read by the child")]);
    // The shell forks the child and waits: its parent is the shell.
    let forked = started_by("\"$0\" pdf-text-child; exit $?");
    let error = Extractor::new(forked, Limits::default())
        .extract(pdf)
        .await
        .expect_err("the parent is another");
    assert!(
        matches!(error, ExtractError::Killed(Death::Exit(2))),
        "{error:?}"
    );
}

/// The tests' child, on a host whose Landlock `fails` as `absent` or `refused` says.
fn on_a_host_whose_landlock(fails: &str) -> Extractor {
    let command = ChildCommand {
        program: child_path(),
        args: ["pdf-text-landlock", fails, "pdf-text-child"]
            .map(OsString::from)
            .to_vec(),
    };
    Extractor::new(command, Limits::default())
}

#[tokio::test]
async fn a_host_without_landlock_reads_behind_the_filter_alone() {
    let extractor = on_a_host_whose_landlock("absent");
    let confinement = extractor.confinement().await.expect("the confinement");
    assert!(confinement.filtered(), "the filter holds");
    assert_eq!(confinement.landlock_abi(), None);
    let pdf = document(&[line(72, 700, "read without Landlock").into_bytes()]).build();
    let read = extractor.extract(pdf).await.expect("read");
    assert_eq!(crate::texts(&read), [(1, "read without Landlock")]);
}

#[tokio::test]
async fn a_host_that_refuses_landlock_says_so_and_reads_nothing() {
    // The kernel has Landlock and will not apply it: the child does not read, and the
    // server hears it as it starts, not at the first PDF.
    let extractor = on_a_host_whose_landlock("refused");
    let error = extractor.confinement().await.expect_err("no confinement");
    assert!(matches!(error, ExtractError::Unavailable(_)), "{error:?}");
    let pdf = document(&[line(72, 700, "never read").into_bytes()]).build();
    let error = extractor.extract(pdf).await.expect_err("nothing read");
    assert!(matches!(error, ExtractError::Unavailable(_)), "{error:?}");
}

#[tokio::test]
async fn finding_out_what_holds_leaves_the_server_free() {
    let abi = landlock_abi().await;
    assert!(abi.is_none_or(|abi| abi >= 1), "{abi:?}");
    let status = std::fs::read_to_string("/proc/self/status").expect("a file is read");
    assert!(
        status.lines().any(|line| line == "NoNewPrivs:\t0"),
        "the server may still gain privileges"
    );
    assert!(
        UdpSocket::bind("127.0.0.1:0").is_ok(),
        "the server may still open a socket"
    );
}
