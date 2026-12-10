//! The bounds of an extractor that no child needs to show.

use std::sync::atomic::AtomicBool;

use super::*;

#[test]
fn by_default_an_extractor_holds_no_more_children_than_the_host_has_cores() {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let held = children_this_host_holds(&Limits::default());
    assert!(held.get() <= cores, "{held} children for {cores} cores");
}

#[test]
fn a_call_turned_away_never_stands_in_the_way_of_one_that_fits() {
    // One thread is turned away again and again (no call may wait); the other joins
    // and leaves alone, so that one place is always free to it.
    let count = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let turned_away = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                assert!(Waiting::join(&count, 0).is_none(), "no call may wait");
            }
        });
        let turned_away = (0..200_000)
            .filter(|_| Waiting::join(&count, 1).is_none())
            .count();
        stop.store(true, Ordering::Relaxed);
        turned_away
    });
    assert_eq!(turned_away, 0, "calls turned away with a place free");
    assert_eq!(count.load(Ordering::Acquire), 0, "every call left");
}

#[tokio::test]
async fn a_pdf_waits_for_the_memory_the_readers_share_and_is_busy_past_the_wall_time() {
    let limits = Limits {
        wall_time: std::time::Duration::from_millis(300),
        ..Limits::default()
    };
    let address_space = limits.address_space_bytes.get();
    // Room for one child of the readers' memory, which an Anki deck's child holds.
    let memory = MemoryBudget::of_bytes(address_space * 3 / 2, fvoci_confine::MemorySource::Host);
    let held = memory
        .reserve(address_space, Instant::now())
        .await
        .expect("the room of one child");
    let missing = ChildCommand::of_executable("/nonexistent/fvoci-child".into());
    let two = NonZeroUsize::new(2).expect("two");
    let extractor =
        Extractor::with_capacity(missing.clone(), limits, two, 2).with_memory(memory.clone());
    let busy = extractor.extract(b"%PDF-1.7".to_vec()).await;
    assert!(matches!(busy, Err(ExtractError::Busy { .. })), "{busy:?}");
    drop(held);
    // With the room given back, a child is started (and this one is not there).
    let started = extractor.extract(b"%PDF-1.7".to_vec()).await;
    assert!(
        matches!(started, Err(ExtractError::Unavailable(_))),
        "{started:?}"
    );
    // One larger than the whole of it never fits.
    let small = MemoryBudget::of_bytes(address_space / 2, fvoci_confine::MemorySource::Host);
    let extractor = Extractor::with_capacity(missing, limits, two, 2).with_memory(small);
    let never = extractor.extract(b"%PDF-1.7".to_vec()).await;
    assert!(
        matches!(&never, Err(ExtractError::Unavailable(why)) if why.to_string().contains("never fits")),
        "{never:?}"
    );
}
