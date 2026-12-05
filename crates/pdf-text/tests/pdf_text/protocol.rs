//! Children that misbehave on purpose (shells standing in for the child): each one's
//! misdeed comes back as a typed error, and the parent kills what it has to.

use std::ffi::OsString;
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fvoci_pdf_text::{ChildCommand, Death, ExtractError, Limits, ProtocolError};

use crate::fixtures::{document, line};

/// A child that runs `script` in the shell.
fn shell(script: &str) -> ChildCommand {
    ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec![OsString::from("-c"), OsString::from(script)],
    }
}

/// What the parent makes of the child `script`, within `limits`.
async fn misbehave(script: &str, limits: &Limits) -> ExtractError {
    let pdf = document(&[line(72, 700, "a page").into_bytes()]).build();
    fvoci_pdf_text::extract(&shell(script), limits, &pdf)
        .await
        .expect_err("a child that misbehaves gives no text")
}

#[tokio::test]
async fn a_child_that_dies_is_killed_by_its_cause() {
    let limits = Limits::default();
    let cases = [
        ("kill -SEGV $$", Death::Aborted),
        ("kill -ABRT $$", Death::Aborted),
        ("kill -XCPU $$", Death::CpuTime),
        ("kill -KILL $$", Death::Signal(9)),
        ("exit 3", Death::Exit(3)),
        ("exit 101", Death::Panicked),
    ];
    for (script, death) in cases {
        let error = misbehave(script, &limits).await;
        assert!(
            matches!(&error, ExtractError::Killed(got) if *got == death),
            "{script}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_child_that_hangs_is_killed_at_the_wall_time() {
    let limits = Limits {
        wall_time: Duration::from_millis(500),
        ..Limits::default()
    };
    for script in [
        "exec sleep 30",
        "cat >/dev/null; exec sleep 30",
        "exec 1>&-; exec sleep 30",
    ] {
        let started = Instant::now();
        let error = misbehave(script, &limits).await;
        assert!(
            matches!(error, ExtractError::TimedOut(_)),
            "{script}: {error:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{script}: {:?}",
            started.elapsed()
        );
    }
}

#[tokio::test]
async fn a_child_that_writes_garbage_breaks_the_protocol() {
    let limits = Limits::default();
    for script in [
        "cat >/dev/null; echo garbage",
        "cat >/dev/null; printf 'FVPDFR01P\\002\\000\\000\\000'",
        "cat >/dev/null",
    ] {
        let error = misbehave(script, &limits).await;
        assert!(
            matches!(error, ExtractError::Protocol(ProtocolError::Garbled(_))),
            "{script}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_child_that_writes_too_much_is_cut_off_and_killed() {
    let limits = Limits {
        total_text_bytes: NonZeroU64::new(64 << 10).expect("64 KiB"),
        ..Limits::default()
    };
    let started = Instant::now();
    let error = misbehave("cat >/dev/null; exec yes", &limits).await;
    assert!(
        matches!(error, ExtractError::Protocol(ProtocolError::TooLong { .. })),
        "{error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_child_that_writes_too_much_and_reads_nothing_is_cut_off_at_once() {
    // The PDF is larger than a pipe holds, so writing it waits on a child that never
    // reads. The child writes past the bound and lives on: its answer, too long, ends
    // the wait, not the wall clock.
    let limits = Limits {
        total_text_bytes: NonZeroU64::new(64 << 10).expect("64 KiB"),
        wall_time: Duration::from_secs(20),
        ..Limits::default()
    };
    let pdf = vec![b'%'; 8 << 20];
    let started = Instant::now();
    let script = "head -c 1000000 /dev/zero; exec sleep 30";
    let error = fvoci_pdf_text::extract(&shell(script), &limits, &pdf)
        .await
        .expect_err("too much");
    assert!(
        matches!(error, ExtractError::Protocol(ProtocolError::TooLong { .. })),
        "{error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_child_that_cannot_be_started_is_unavailable() {
    let command = ChildCommand::of_executable(PathBuf::from("/nonexistent/fvoci-server"));
    let pdf = document(&[line(72, 700, "a page").into_bytes()]).build();
    let error = fvoci_pdf_text::extract(&command, &Limits::default(), &pdf)
        .await
        .expect_err("no child");
    assert!(matches!(error, ExtractError::Unavailable(_)), "{error:?}");
    assert_eq!(error.code(), "unavailable");
}
