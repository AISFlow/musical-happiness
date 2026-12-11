//! The budget: what a reservation that would pass it does. Where its memory is read is
//! the kernel's files' (`kernel::tests`).

use std::time::{Duration, Instant};

use super::*;

const GIB: u64 = 1024 * MIB;

#[tokio::test]
async fn a_child_that_would_pass_the_budget_waits_for_room_and_one_past_it_never_starts() {
    // Room for one child of 1 GiB, not two.
    let budget = MemoryBudget::of_bytes(GIB + GIB / 2, MemorySource::Configured);
    assert_eq!(budget.children_of(GIB), Some(1));
    let first = budget
        .reserve(GIB, Instant::now())
        .await
        .expect("room for the first, even at its deadline");
    let started = Instant::now();
    let second = budget
        .reserve(GIB, started + Duration::from_millis(200))
        .await;
    assert_eq!(second.err(), Some(Unreserved::Busy));
    assert!(started.elapsed() >= Duration::from_millis(200), "it waited");
    let waiting = budget.reserve(GIB, Instant::now() + Duration::from_secs(30));
    let (reserved, ()) = tokio::join!(waiting, async move { drop(first) });
    let third = reserved.expect("the first gave its room back");
    let larger = budget
        .reserve(2 * GIB, Instant::now() + Duration::from_secs(30))
        .await;
    assert_eq!(
        larger.err(),
        Some(Unreserved::NeverFits {
            wanted: 2 * GIB,
            budget: GIB + GIB / 2,
        }),
        "refused at once, not queued behind the third"
    );
    drop(third);
    let none = MemoryBudget::unbounded();
    assert_eq!(none.bytes(), None);
    let _any = none
        .reserve(u64::MAX, Instant::now())
        .await
        .expect("no budget admits every child");
}
