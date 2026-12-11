//! Collections made to hurt their reader: each ends with the child refused or killed,
//! within the deadline, and no child left behind.

use std::time::{Duration, Instant};

use fvoci_anki_collection::fixtures::{base, database, shared_btree, shared_overflow};
use fvoci_anki_collection::{Death, Limits, ReadError};

use super::{child, read, read_by};

#[tokio::test]
async fn a_btree_whose_pages_are_shared_is_refused_at_once() {
    // R2 N1: 581⁵ paths to one card in 44 KiB; `count(*)` over it runs for days.
    let bytes = shared_btree(5);
    assert!(bytes.len() <= 48 * 1024, "{} bytes", bytes.len());
    let started = Instant::now();
    let read = read(&bytes).await;
    assert!(
        matches!(&read, Err(ReadError::Unreadable(why)) if why.contains("cards table is damaged")),
        "{read:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn notes_that_share_their_overflow_pages_are_refused() {
    // R1's probe: 2,000 notes of 200 KiB each in a file of 1.2 MiB.
    let read = read(&shared_overflow(2_000, 50)).await;
    assert!(
        matches!(&read, Err(ReadError::Unreadable(why)) if why.contains("pages are shared")),
        "{read:?}"
    );
}

/// The processes of this machine whose arguments hold `argument`.
#[cfg(target_os = "linux")]
fn processes_with(argument: &str) -> usize {
    let entries = std::fs::read_dir("/proc").expect("/proc");
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|cmdline| {
            cmdline
                .split(|&byte| byte == 0)
                .any(|word| word == argument.as_bytes())
        })
        .count()
}

#[tokio::test]
async fn a_statement_that_never_yields_ends_with_its_child_at_the_deadline() {
    // `count(*)` over the shared b-tree: no progress handler sees it, and only the
    // parent's deadline ends it.
    let mut command = child();
    command.args.push("probe-count".into());
    let within = Duration::from_secs(2);
    let started = Instant::now();
    let read = read_by(command, &shared_btree(5), &Limits::default(), within).await;
    let took = started.elapsed();
    assert!(matches!(read, Err(ReadError::TimedOut(_))), "{read:?}");
    assert!(
        took >= within && took < within + Duration::from_secs(5),
        "{took:?}"
    );
    #[cfg(target_os = "linux")]
    assert_eq!(processes_with("probe-count"), 0, "the child is gone");
}

/// A collection whose schema SQLite holds in some 280 MB as it loads it: 2,000 partial
/// indexes, the condition of each a list of 1,900 values.
fn heavy_schema() -> Vec<u8> {
    use std::fmt::Write as _;
    let list = vec!["0"; 1_900].join(",");
    let mut script = base();
    for table in 0..2_000 {
        write!(
            script,
            "\nCREATE TABLE b{table} (x); CREATE INDEX i{table} ON b{table} (x) WHERE x IN ({list});"
        )
        .expect("a table");
    }
    database(&script)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_deck_that_makes_sqlite_allocate_past_the_address_space_is_refused_or_killed() {
    let bytes = heavy_schema();
    let within = Duration::from_secs(60);
    let read = read_by(child(), &bytes, &Limits::default(), within).await;
    assert!(read.is_ok(), "within 1 GiB it is read: {read:?}");
    let limits = Limits {
        address_space_bytes: (192 * 1024 * 1024).try_into().expect("192 MiB"),
        ..Limits::default()
    };
    let read = read_by(child(), &bytes, &limits, within).await;
    assert!(
        matches!(&read, Err(ReadError::Unreadable(why)) if why.contains("out of memory"))
            || matches!(read, Err(ReadError::Killed(Death::Aborted))),
        "{read:?}"
    );
}
