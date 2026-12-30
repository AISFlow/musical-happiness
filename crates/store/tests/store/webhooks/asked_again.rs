//! What is asked for again: a delivery while its post is under way, at once with others
//! or with the purge, of more than an organization may ask for, or of an endpoint that is
//! turned off; and the one test of an endpoint still to be posted.

use fvoci_model::new_id;
use fvoci_store::{Redelivery, Settled};

use super::{
    CREATED, Gate, Hooked, LIMITS, NOW, T0, Turned, claim, claim_as, delivered, endpoint, failed,
    limits, meet, purge, rows, settle,
};

/// A delivery asked for again while its post is under way waits for that post, and what
/// that settles is the request before: it is posted again, with every attempt again.
#[tokio::test]
async fn a_delivery_asked_for_again_while_it_is_posted_is_posted_again() {
    let test = Hooked::owed_one().await;
    let first = claim(&test, NOW).await;
    assert_eq!(first.len(), 1);
    let asked = test.ask_again(&first[0].event.id, 100).await;
    assert_eq!(asked, Redelivery::Queued);
    let beside = claim(&test, NOW + 50).await;
    assert!(beside.is_empty(), "its post is under way");
    let late = settle(&test, &first[0], delivered(NOW + 100)).await;
    assert_eq!(late, Settled::Stale);
    let again = claim(&test, NOW + 200).await;
    assert_eq!(again.len(), 1, "due again at once");
    assert_eq!(again[0].attempt, 1, "with every attempt again");
    let settled = settle(&test, &again[0], delivered(NOW + 300)).await;
    assert_eq!(settled, Settled::Done);
    assert!(claim(&test, NOW + 400).await.is_empty(), "delivered");
}

/// An endpoint has one test at most still to be posted: asked for another, that one
/// is answered, due now unless its post is under way.
#[tokio::test]
async fn an_endpoint_has_one_test_still_to_be_posted() {
    let test = Hooked::hearing(CREATED).await;
    let ask = async || {
        let event_id = new_id();
        let noted = test.note_webhook_test(&test.endpoint, &event_id, &test.alice);
        noted.await.expect("noted").expect("the endpoint is on")
    };
    let first = ask().await;
    assert_eq!(ask().await, first, "the same test");
    assert_eq!(rows(&test).await, 1);

    let tried = claim(&test, NOW).await;
    let system = test.system();
    let backed_off = system.settle_webhook_delivery(&tried[0], failed(NOW), T0 * 3, LIMITS);
    assert_eq!(backed_off.await.expect("settled"), Settled::Done);
    let waiting = claim(&test, NOW + 1).await;
    assert!(waiting.is_empty(), "waiting to be tried again");
    assert_eq!(ask().await.event_id, first.event_id);
    let again = claim(&test, NOW + 2).await;
    assert_eq!(again.len(), 1, "due now, asked for again");
    assert_eq!(ask().await.event_id, first.event_id);
    let beside = claim(&test, NOW + 3).await;
    assert!(beside.is_empty(), "its post under way, it is left to it");
    let went = settle(&test, &again[0], delivered(NOW + 4)).await;
    assert_eq!(went, Settled::Done);
    let second = ask().await.event_id;
    assert_ne!(second, first.event_id, "a new test once it went");
    assert_eq!(rows(&test).await, 2);
}

/// An organization has no more deliveries asked for again and not yet settled than it
/// may: one asked for again twice counts once, and one that settles makes room.
#[tokio::test]
async fn an_organization_asks_again_for_so_many_deliveries_at_once() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1", "2"]).await;
    let events = test.deliver(NOW).await;
    let ask = async |event: &str| test.ask_again(event, 2).await;
    assert_eq!(ask(&events[0]).await, Redelivery::Queued);
    assert_eq!(ask(&events[1]).await, Redelivery::Queued);
    assert_eq!(ask(&events[2]).await, Redelivery::TooMany);
    assert_eq!(ask(&events[0]).await, Redelivery::Queued, "counted once");
    let mut again = claim(&test, NOW + 1).await;
    again.retain(|one| one.event.id == events[0]);
    let went = settle(&test, &again[0], delivered(NOW + 2)).await;
    assert_eq!(went, Settled::Done);
    assert_eq!(ask(&events[2]).await, Redelivery::Queued, "one settled");
}

/// A settled delivery asked for again while the retention's purge picks it stays: the
/// purge deletes the row as the request left it, settled no more.
#[tokio::test]
async fn a_delivery_asked_for_again_while_the_purge_picks_it_stays() {
    let test = Hooked::owed_one().await;
    let event = test.deliver(NOW).await.remove(0);
    // The request's write stops once done, until let go; the purge waits for its row.
    let gate = Gate::close(&test, "UPDATE").await;
    let met = meet(gate, test.ask_again(&event, 100), purge(&test, NOW + 1)).await;
    assert_eq!(met, (Redelivery::Queued, 0), "settled no more");
    assert_eq!(claim(&test, NOW + 2).await.len(), 1, "posted again");
}

/// A test asked for again while a new one is being noted waits for it, then is refused
/// (`webhook_deliveries_pending_test_key`): an endpoint has one test still to be posted.
#[tokio::test]
async fn a_test_asked_for_again_while_another_is_noted_waits_and_is_refused() {
    let test = Hooked::hearing(CREATED).await;
    let note = async || {
        let event_id = new_id();
        let noted = test.note_webhook_test(&test.endpoint, &event_id, &test.alice);
        let noted = noted.await.expect("noted").expect("the endpoint is on");
        noted.event_id
    };
    let first = note().await;
    test.deliver(NOW).await;

    let gate = Gate::close(&test, "INSERT").await;
    let (second, asked) = meet(gate, note(), test.ask_again(&first, 100)).await;
    assert_ne!(second, first);
    assert_eq!(asked, Redelivery::TestPending, "not refused by the index");

    // Once the other went, the first is asked for again.
    assert_eq!(test.deliver(NOW + 1).await, [second]);
    assert_eq!(test.ask_again(&first, 100).await, Redelivery::Queued);
}

/// Two deliveries asked for again at once, where the organization may ask for one more,
/// are answered one after the other: the second finds the first, and is refused.
#[tokio::test]
async fn two_deliveries_asked_for_again_at_once_take_the_last_place_in_turn() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1"]).await;
    let events = test.deliver(NOW).await;
    let gate = Gate::close(&test, "UPDATE").await;
    let [first, second] = [&events[0], &events[1]].map(|event| test.ask_again(event, 1));
    let met = meet(gate, first, second).await;
    assert_eq!(met, (Redelivery::Queued, Redelivery::TooMany));
}

/// A delivery asked for again while its post is under way keeps no lease of that
/// post: settling late, the post leaves no place of its endpoint taken.
#[tokio::test]
async fn a_delivery_asked_for_again_frees_the_place_of_the_post_before() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1"]).await;
    let first = claim_as(&test, NOW, limits(4)).await;
    assert_eq!(first.len(), 2);
    for claimed in &first {
        let asked = test.ask_again(&claimed.event.id, 100).await;
        assert_eq!(asked, Redelivery::Queued);
        let late = settle(&test, claimed, delivered(NOW + 100)).await;
        assert_eq!(late, Settled::Stale);
    }
    let again = claim_as(&test, NOW + 200, limits(4)).await;
    assert_eq!(again.len(), 2, "due again, the places before free");
}

/// A delivery asked for again while its post is under way is parked as any other once
/// its endpoint is turned off: what it waits for is no lease, and it is due at no time.
#[tokio::test]
async fn a_delivery_asked_for_again_is_parked_when_its_endpoint_turns_off() {
    let test = Hooked::owed_one().await;
    let first = claim(&test, NOW).await;
    let asked = test.ask_again(&first[0].event.id, 100).await;
    assert_eq!(asked, Redelivery::Queued);
    test.turn(Turned::Off).await;
    let late = settle(&test, &first[0], delivered(NOW + 100)).await;
    assert_eq!(late, Settled::Stale);
    assert_eq!(test.due_at_no_time().await, 1, "parked");
}

/// A delivery asked for again whose endpoint is turned off before it is posted waits
/// for no post: it takes no place of those the organization asked for again.
#[tokio::test]
async fn a_delivery_asked_for_again_and_parked_takes_no_place_of_those_asked_again() {
    let mut test = Hooked::hearing(CREATED).await;
    let other = endpoint(&test, &test.alice, CREATED).await;
    test.write(&["c"]).await;
    let events = test.deliver(NOW).await;
    assert_eq!(events.len(), 2, "one post to each endpoint");
    assert_eq!(test.ask_again(&events[0], 1).await, Redelivery::Queued);
    test.turn(Turned::Off).await;
    assert_eq!(test.due_at_no_time().await, 1, "parked");
    test.endpoint = other;
    let asked = test.ask_again(&events[0], 1).await;
    assert_eq!(asked, Redelivery::Queued, "the parked one is not counted");
}
