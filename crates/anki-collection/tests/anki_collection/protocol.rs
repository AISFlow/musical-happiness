//! Children that break the protocol: what they write is not taken, and each ends.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fvoci_anki_collection::fixtures::{base, database};
use fvoci_anki_collection::{ChildCommand, Death, Limits, ProtocolError, ReadError};

use super::{read_by, shell};

/// The magic and a creation: the start of an answer.
const START: &str = r"printf 'FVANKR01C\010\000\000\000\000\000\000\000\000\000\000\000'";

async fn answered(script: &str) -> Result<fvoci_anki_collection::Collection, ReadError> {
    let limits = Limits {
        cards: 1.try_into().expect("one"),
        ..Limits::default()
    };
    read_by(
        shell(script),
        &database(&base()),
        &limits,
        Duration::from_secs(20),
    )
    .await
}

#[tokio::test]
async fn an_answer_that_does_not_begin_as_one_is_garbled() {
    let read = answered("printf 'NOTANKI!'").await;
    assert!(
        matches!(read, Err(ReadError::Protocol(ProtocolError::Garbled(_)))),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_frame_longer_than_its_kind_may_be_ends_the_child_at_its_head() {
    let started = Instant::now();
    let read = answered(&format!(
        r"{START}; printf 'D\377\377\377\177'; cat /dev/zero"
    ))
    .await;
    assert!(
        matches!(
            read,
            Err(ReadError::Protocol(ProtocolError::TooLong { .. }))
        ),
        "{read:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn frames_past_their_count_end_the_child() {
    let row = r"printf 'U\012\000\000\000\001\000\000\000a\001\000\000\000b'";
    let read = answered(&format!("{START}; while :; do {row}; done")).await;
    assert!(
        matches!(read, Err(ReadError::Protocol(ProtocolError::Garbled(why))) if why.contains("more rows left out")),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_malformed_record_is_garbled() {
    let read = answered(&format!(
        r"{START}; printf 'K\012\000\000\000\000\000\000\000\000\000\000\000\000\000E\000\000\000\000'"
    ))
    .await;
    assert!(
        matches!(
            read,
            Err(ReadError::Protocol(ProtocolError::Garbled("a card is cut")))
        ),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_child_that_dies_or_exits_without_an_end_is_no_collection() {
    let killed = answered(&format!("{START}; kill -9 $$")).await;
    assert!(
        matches!(killed, Err(ReadError::Killed(Death::Signal(9)))),
        "{killed:?}"
    );
    let exited = answered(&format!("{START}; exit 3")).await;
    assert!(
        matches!(exited, Err(ReadError::Killed(Death::Exit(3)))),
        "{exited:?}"
    );
    let quiet = answered(START).await;
    assert!(
        matches!(quiet, Err(ReadError::Protocol(ProtocolError::Garbled(why))) if why.contains("ended before")),
        "{quiet:?}"
    );
}

#[tokio::test]
async fn a_child_that_says_nothing_is_killed_at_the_deadline() {
    let within = Duration::from_secs(1);
    let started = Instant::now();
    let read = read_by(
        shell("sleep 30"),
        &database(&base()),
        &Limits::default(),
        within,
    )
    .await;
    assert!(matches!(read, Err(ReadError::TimedOut(_))), "{read:?}");
    assert!(
        started.elapsed() < within + Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_child_that_cannot_confine_itself_or_start_makes_the_reader_unavailable() {
    let refused =
        answered(r"printf 'FVANKR01X\017\000\000\000\004\012\000\000\000no seccomp'").await;
    assert!(
        matches!(&refused, Err(ReadError::Unavailable(why)) if why.to_string() == "no seccomp"),
        "{refused:?}"
    );
    let missing = ChildCommand::of_executable(PathBuf::from("/nonexistent/fvoci-child"));
    let read = read_by(
        missing,
        &database(&base()),
        &Limits::default(),
        Duration::from_secs(5),
    )
    .await;
    assert!(matches!(read, Err(ReadError::Unavailable(_))), "{read:?}");
}
