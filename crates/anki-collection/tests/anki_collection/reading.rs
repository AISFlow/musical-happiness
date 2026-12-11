//! Honest collections, read in the child as in process.

use std::time::{Duration, Instant};

use fvoci_anki_collection::fixtures::{base, database};
use fvoci_anki_collection::{Limits, ReadError, Reader};

use super::{Copy, child, read, read_by};

#[tokio::test]
async fn a_deck_read_in_the_child_is_the_deck_read_in_process() {
    let bytes = database(&base());
    let in_child = read(&bytes).await.expect("read in the child");
    let copy = Copy::of(&bytes);
    let deadline = Instant::now() + Duration::from_secs(60);
    let in_process = Reader::in_process()
        .read(&copy.0, &Limits::default(), deadline)
        .await
        .expect("read in process");
    assert_eq!(in_child, in_process);
    assert_eq!(in_child.cards.len(), 1);
    assert_eq!(in_child.last_reviews.get(&100), Some(&7));
}

#[tokio::test]
async fn the_child_says_what_confines_it() {
    let reader = Reader::new(
        child(),
        std::num::NonZeroUsize::MIN,
        fvoci_anki_collection::MemoryBudget::unbounded(),
    )
    .expect("a reader");
    let confinement = reader.confinement().await.expect("what confines the child");
    // CI and the server's image run Linux on x86_64 or aarch64: the filter holds there.
    assert_eq!(
        confinement.filtered(),
        cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )),
        "{confinement:?}"
    );
    // The killer of a host or a cgroup out of memory takes the child before the server:
    // its score is the most there is, as it read it back.
    assert_eq!(
        confinement.oom_score_adj(),
        cfg!(target_os = "linux").then_some(1000),
        "{confinement:?}"
    );
}

#[tokio::test]
async fn a_collection_past_its_limit_starts_no_child_and_an_empty_one_is_no_collection() {
    let bytes = database(&base());
    let limits = Limits {
        collection_bytes: 1_000.try_into().expect("1,000"),
        ..Limits::default()
    };
    let read = read_by(child(), &bytes, &limits, Duration::from_secs(60)).await;
    assert!(matches!(read, Err(ReadError::TooLarge { .. })), "{read:?}");
    let empty = super::read(&[]).await;
    assert!(matches!(empty, Err(ReadError::NotAnki(_))), "{empty:?}");
}

#[tokio::test]
async fn a_collection_with_sqlites_statistics_is_read_under_the_filter() {
    // SQLite loads and sorts `sqlite_stat4` itself as the schema loads: in memory, with
    // no call the child's filter forbids.
    use std::fmt::Write as _;
    let mut script = base();
    script.push_str("\nCREATE INDEX by_type ON notes (mid);");
    for id in 11..400 {
        write!(
            script,
            "\nINSERT INTO notes VALUES ({id}, {}, '', 'x');",
            id % 7
        )
        .expect("a note");
    }
    script.push_str("\nANALYZE;");
    let collection = read(&database(&script)).await.expect("read in the child");
    assert_eq!(collection.notes.len(), 390);
}
