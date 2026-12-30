use super::*;

/// A connection sends as many frames at once as it may in a second, and then
/// one more with every part of a second that passes; a command or frame that is
/// answered with a whole document counts as five.
#[test]
fn frames_are_admitted_at_their_rate() {
    let mut now = Instant::now();
    let mut rate = FrameRate::new(10, now);
    assert!((0..10).all(|_| rate.admits(1, now)), "ten at once");
    assert!(!rate.admits(1, now), "and no eleventh");
    now += Duration::from_millis(99);
    assert!(!rate.admits(1, now), "not yet a tenth of a second");
    now += Duration::from_millis(1);
    assert!(rate.admits(1, now), "one more");
    assert!(!rate.admits(1, now), "and only one");
    // Parts of a millisecond are not lost between two counts.
    for _ in 0..200 {
        now += Duration::from_micros(500);
        let _ = rate.admits(1, now);
    }
    now += Duration::from_millis(500);
    assert!(rate.admits(WHOLE_DOCUMENT, now), "five after half a second");
    assert!(!rate.admits(1, now), "which were all");
    // A pause saves a second's worth and no more.
    now += Duration::from_secs(30);
    assert!(
        rate.admits(WHOLE_DOCUMENT, now) && rate.admits(WHOLE_DOCUMENT, now),
        "ten again"
    );
    assert!(!rate.admits(1, now), "and no more for the wait");
    // A timestamp earlier than `counted_to` does not panic or add budget.
    let earlier = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
    assert!(!rate.admits(1, earlier), "earlier timestamp adds no budget");
}

/// What a client sent within its rate while the server was at the connection's
/// steps is admitted when the server comes to it, all at once.
#[test]
fn the_time_of_the_servers_steps_is_not_the_clients() {
    let mut now = Instant::now();
    let mut rate = FrameRate::new(10, now);
    assert!((0..10).all(|_| rate.admits(1, now)), "ten at once");
    // A step of six seconds, during which sixty frames came in.
    now += Duration::from_secs(6);
    rate.at_steps += Duration::from_secs(6);
    assert!((0..60).all(|_| rate.admits(1, now)), "sixty that waited");
    assert!(!rate.admits(1, now), "and no more");
    // However long the server took, no more than a minute's worth is saved.
    now += Duration::from_secs(600);
    rate.at_steps += Duration::from_secs(600);
    assert!((0..600).all(|_| rate.admits(1, now)), "a minute's worth");
    assert!(!rate.admits(1, now), "and no more");
}

/// A paused rate clock holds its instant across reads and moves only when advanced.
#[cfg(feature = "test-util")]
#[test]
fn paused_rate_clock_moves_only_when_advanced() {
    let clock = RateClock::default();
    clock.pause();
    let start = clock.now();
    assert_eq!(clock.now(), start, "held at the paused instant");
    clock.pause();
    assert_eq!(clock.now(), start, "pausing again keeps the same instant");
    clock.advance(Duration::from_millis(250));
    assert_eq!(
        clock.now().duration_since(start),
        Duration::from_millis(250),
        "advanced by the requested duration"
    );

    // Advancing an unpaused clock pauses it first and holds the advanced instant.
    let unpaused = RateClock::default();
    let before = unpaused.now();
    unpaused.advance(Duration::from_millis(100));
    let advanced = unpaused.now();
    assert!(
        advanced.saturating_duration_since(before) >= Duration::from_millis(100),
        "advanced at least the requested duration"
    );
    assert_eq!(unpaused.now(), advanced, "stays held after auto-pausing");
}
