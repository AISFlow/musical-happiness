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
