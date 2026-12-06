//! The child's confinement, act by act. The tests' child confines itself with the
//! server's own steps (`run_if_probe`, the same function as `run_if_child`) and then
//! tries one act the steps should have closed; unconfined, the same act is done. Each
//! refusal is the error of the step that closes it: `ENOENT` for a descriptor closed,
//! `EAGAIN` for the limit of processes, `EACCES` for Landlock and `EPERM` for the
//! filter of system calls. Every confined answer says the death signal is still set
//! once the other steps are taken.

use std::ffi::OsString;
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use fvoci_pdf_text::{ChildCommand, Confinement, Death, ExtractError, Extractor, Limits};

use crate::fixtures::{document, line};

/// The probe of the tests' child, `confined` or `unconfined`, doing `act`.
fn probe(confinement: &str, act: &str) -> ChildCommand {
    ChildCommand {
        program: child_path(),
        args: ["pdf-text-probe", confinement, act]
            .map(OsString::from)
            .to_vec(),
    }
}

fn child_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fvoci-pdf-text-child"))
}

/// What the probe `command` says of its act on `argument`.
async fn outcome(command: ChildCommand, argument: &str) -> String {
    let extraction = Extractor::new(command, Limits::default())
        .extract(argument.as_bytes())
        .await
        .expect("the probe answers");
    extraction.pages()[0].text().to_owned()
}

/// What the probe says of `act` on `argument`, confined and then unconfined.
async fn both(act: &str, argument: &str) -> (String, String) {
    let confined = outcome(probe("confined", act), argument).await;
    let unconfined = outcome(probe("unconfined", act), argument).await;
    (confined, unconfined)
}

/// A confined act refused with `errno`.
fn refused(errno: i32) -> String {
    format!("refused {errno}; death signal SIGKILL")
}

/// An unconfined act done.
const DONE: &str = "done; death signal none";

/// What Landlock does to an act on a file: refuses it if this kernel has Landlock.
fn by_landlock() -> String {
    let confinement = Confinement::of_this_host().expect("the confinement of this host");
    if confinement.landlock_abi().is_some() {
        refused(libc::EACCES)
    } else {
        "done; death signal SIGKILL".to_owned()
    }
}

/// A file of this test alone, with some bytes, readable and writable by its owner.
fn scratch_file(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "fvoci-pdf-text-confinement-{name}-{}",
        std::process::id()
    ));
    std::fs::write(&path, b"outside the child").expect("a scratch file");
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).expect("its mode");
    path
}

fn text(path: &std::path::Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

#[tokio::test]
async fn the_child_cannot_read_the_environment_of_the_server() {
    let (confined, unconfined) = both("environ", "").await;
    assert_eq!(confined, by_landlock());
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_read_a_file_outside() {
    let file = scratch_file("read");
    let (confined, unconfined) = both("read", text(&file)).await;
    let _ = std::fs::remove_file(&file);
    assert_eq!(confined, by_landlock());
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_remove_a_file() {
    let file = scratch_file("unlink");
    let confined = outcome(probe("confined", "unlink"), text(&file)).await;
    let kept = file.exists();
    let unconfined = outcome(probe("unconfined", "unlink"), text(&file)).await;
    assert_eq!(confined, by_landlock());
    assert_eq!(
        kept,
        confined != "done; death signal SIGKILL",
        "kept when refused"
    );
    assert_eq!(unconfined, DONE);
    assert!(!file.exists(), "removed unconfined");
}

#[tokio::test]
async fn the_child_cannot_change_the_mode_of_a_file() {
    let file = scratch_file("chmod");
    let mode = |file: &PathBuf| file.metadata().expect("its metadata").permissions().mode() & 0o777;
    let confined = outcome(probe("confined", "chmod"), text(&file)).await;
    let kept = mode(&file);
    let unconfined = outcome(probe("unconfined", "chmod"), text(&file)).await;
    let changed = mode(&file);
    let _ = std::fs::remove_file(&file);
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(kept, 0o644, "the mode it had");
    assert_eq!(unconfined, DONE);
    assert_eq!(changed, 0o600, "the mode the probe gave");
}

#[tokio::test]
async fn the_child_cannot_change_the_times_of_a_file() {
    let file = scratch_file("utime");
    let modified = |file: &PathBuf| {
        file.metadata()
            .expect("its metadata")
            .modified()
            .expect("a time")
    };
    let before = modified(&file);
    let confined = outcome(probe("confined", "utime"), text(&file)).await;
    let kept = modified(&file);
    let unconfined = outcome(probe("unconfined", "utime"), text(&file)).await;
    let changed = modified(&file);
    let _ = std::fs::remove_file(&file);
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(kept, before, "the time it had");
    assert_eq!(unconfined, DONE);
    assert_ne!(changed, before, "the time the probe gave");
}

#[tokio::test]
async fn the_child_cannot_connect_over_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = listener.local_addr().expect("its address").to_string();
    let (confined, unconfined) = both("tcp", &address).await;
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_send_over_udp() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let address = socket.local_addr().expect("its address").to_string();
    let (confined, unconfined) = both("udp", &address).await;
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_start_a_process() {
    let (confined, unconfined) = both("fork", "").await;
    // Root is exempt from the limit of processes; the server's image runs as uid 10001,
    // and CI as a user too.
    if !rustix::process::getuid().is_root() {
        assert_eq!(confined, refused(libc::EAGAIN));
    }
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_signal_the_server() {
    let (confined, unconfined) = both("kill", "").await;
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_cannot_change_the_limits_of_the_server() {
    // This process's own limit of core files, set again: nothing changes if it passes.
    let core = rustix::process::getrlimit(rustix::process::Resource::Core);
    let value =
        |limit: Option<u64>| limit.map_or_else(|| "inf".to_owned(), |limit| limit.to_string());
    let argument = format!("{} {}", value(core.current), value(core.maximum));
    let (confined, unconfined) = both("prlimit", &argument).await;
    assert_eq!(confined, refused(libc::EPERM));
    assert_eq!(unconfined, DONE);
}

#[tokio::test]
async fn the_child_keeps_no_descriptor_it_was_left() {
    // A shell opens 9 without close-on-exec and becomes the probe.
    let left_open = |confinement: &str| ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: [
            "-c",
            "exec 9</dev/null; exec \"$0\" pdf-text-probe \"$1\" fd",
        ]
        .map(OsString::from)
        .into_iter()
        .chain([child_path().into_os_string(), confinement.into()])
        .collect(),
    };
    let confined = outcome(left_open("confined"), "").await;
    let unconfined = outcome(left_open("unconfined"), "").await;
    assert_eq!(confined, refused(libc::ENOENT));
    assert_eq!(unconfined, DONE);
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
        .extract(&pdf)
        .await
        .expect("the child's parent wrote the request");
    assert_eq!(crate::texts(&direct), [(1, "read by the child")]);
    // The shell forks the child and waits: its parent is the shell.
    let forked = started_by("\"$0\" pdf-text-child; exit $?");
    let error = Extractor::new(forked, Limits::default())
        .extract(&pdf)
        .await
        .expect_err("the parent is another");
    assert!(
        matches!(error, ExtractError::Killed(Death::Exit(2))),
        "{error:?}"
    );
}

#[test]
fn finding_out_what_holds_leaves_the_calling_thread_free() {
    let confinement = Confinement::of_this_host().expect("the confinement of this host");
    assert!(confinement.reads(), "the filter loads on this host");
    let status = std::fs::read_to_string("/proc/thread-self/status").expect("a file is read");
    assert!(
        status.lines().any(|line| line == "NoNewPrivs:\t0"),
        "the calling thread may still gain privileges"
    );
    assert!(
        UdpSocket::bind("127.0.0.1:0").is_ok(),
        "the calling thread may still open a socket"
    );
}
