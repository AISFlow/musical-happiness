//! Unit tests of the migration hub: the slot an inspection holds.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::inspection_work;
use crate::app::slots::{Busy, Slots, spawn_blocking_holding};

/// An inspection answered at its deadline, its parser left reading off the runtime (as
/// a multipart file's late Evernote read is), holds the user's one slot until the parser
/// ends: the next inspection of the user is refused until then.
#[tokio::test(flavor = "current_thread")]
async fn a_late_inspection_holds_its_slot_until_the_parser_it_left_running_ends() {
    let slots = Slots::new(1);
    let slot = slots.take("a").expect("a's slot");
    let (release, parsing) = mpsc::channel::<()>();
    let inspection = async move {
        let _left_running = spawn_blocking_holding(move || parsing.recv());
        "answered at the deadline"
    };
    assert_eq!(
        inspection_work(slot, inspection).await,
        "answered at the deadline"
    );
    assert_eq!(
        slots.take("a").err(),
        Some(Busy::User),
        "the parser still reading holds a's slot"
    );
    release.send(()).expect("the parser ends");
    let given_back = Instant::now() + Duration::from_secs(10);
    while slots.take("a").is_err() {
        assert!(Instant::now() < given_back, "the slot is given back");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
