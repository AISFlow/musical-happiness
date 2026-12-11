//! The children are admitted by the memory they may take together: a child whose
//! address space would pass what is left of the budget waits for room until its deadline
//! and is refused as busy, and one larger than the whole budget is refused at once;
//! neither is ever started. Nor is one past the deadline.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fvoci_anki_collection::fixtures::{base, database};
use fvoci_anki_collection::{ChildCommand, Limits, MemoryBudget, MemorySource, ReadError, Reader};

use super::{Copy, shell};

/// A directory of the test's own, removed when dropped.
struct Marks(PathBuf);

impl Marks {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "fvoci-anki-collection-started-{}",
            fvoci_model::new_id()
        ));
        std::fs::create_dir_all(&path).expect("a directory");
        Self(path)
    }

    /// How many children said they started.
    fn started(&self) -> usize {
        std::fs::read_dir(&self.0).map_or(0, Iterator::count)
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        // A directory left behind is the temporary directory's to clear.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A child that says in `marks` that it started, then says nothing for `seconds`.
fn marking(marks: &Path, seconds: u32) -> ChildCommand {
    shell(&format!(
        ": > '{}'/started-$$; sleep {seconds}",
        marks.display()
    ))
}

/// A budget of `mebibytes`, as an operator would configure it.
fn budget(mebibytes: u64) -> MemoryBudget {
    MemoryBudget::of_bytes(mebibytes * 1024 * 1024, MemorySource::Configured)
}

#[tokio::test]
async fn a_child_that_would_pass_the_memory_budget_waits_and_is_never_started() {
    let marks = Marks::new();
    let limits = Limits::default();
    let child_mib = limits.address_space_bytes.get() / (1024 * 1024);
    // Two places by the cores, room for one child of the memory: the second waits.
    let two = NonZeroUsize::new(2).expect("two");
    let reader =
        Reader::new(marking(&marks.0, 3), two, budget(child_mib * 3 / 2)).expect("a reader");
    let copy = Copy::of(&database(&base()));
    let first = reader.read(&copy.0, &limits, Instant::now() + Duration::from_secs(20));
    let second = async {
        let waited = Instant::now();
        while marks.started() == 0 && waited.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let deadline = Instant::now() + Duration::from_millis(700);
        let read = reader.read(&copy.0, &limits, deadline).await;
        (read, Instant::now() >= deadline)
    };
    let (first, (second, waited)) = tokio::join!(first, second);
    assert!(matches!(second, Err(ReadError::Busy)), "{second:?}");
    assert!(waited, "it waited for room until its deadline");
    assert!(first.is_err(), "the first child answers nothing: {first:?}");
    assert_eq!(marks.started(), 1, "the second child was never started");
}

#[tokio::test]
async fn a_child_larger_than_the_whole_budget_is_refused_at_once_and_never_started() {
    let marks = Marks::new();
    let limits = Limits::default();
    let child_mib = limits.address_space_bytes.get() / (1024 * 1024);
    let reader = Reader::new(
        marking(&marks.0, 3),
        NonZeroUsize::MIN,
        budget(child_mib - 1),
    )
    .expect("a reader");
    let copy = Copy::of(&database(&base()));
    let asked = Instant::now();
    let read = reader
        .read(&copy.0, &limits, asked + Duration::from_secs(20))
        .await;
    assert!(
        matches!(&read, Err(ReadError::Unavailable(why)) if why.to_string().contains("never fits")),
        "{read:?}"
    );
    assert!(
        asked.elapsed() < Duration::from_secs(5),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(marks.started(), 0);
}

#[tokio::test]
async fn no_child_is_started_past_the_deadline() {
    // The executable does not exist: a child started would make the reader unavailable.
    let missing = ChildCommand::of_executable(PathBuf::from("/nonexistent/fvoci-child"));
    let reader =
        Reader::new(missing, NonZeroUsize::MIN, MemoryBudget::unbounded()).expect("a reader");
    let copy = Copy::of(&database(&base()));
    let read = reader
        .read(&copy.0, &Limits::default(), Instant::now())
        .await;
    assert!(matches!(read, Err(ReadError::TimedOut(_))), "{read:?}");
}
