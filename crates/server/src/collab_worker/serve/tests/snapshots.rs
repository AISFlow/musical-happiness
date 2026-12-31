//! The lazy snapshot of a held document: when the state after the last update is kept,
//! what it frees, and what a refused update is restored from.

use fvoci_collab::testing::Editor;

use super::super::*;
use super::{ask, close, limits, opened, paragraphs, refuse_as_too_large, take};

/// Verifies lazy snapshot cadence (`SNAPSHOT_SINCE_GAP`) and bounded rollback: live fast-path
/// takes defer `last_state` encoding until `SNAPSHOT_SINCE_GAP` entries accumulate, a first
/// `Dirty` refusal replays only the short tail and rebases onto the settled state (`since`
/// cleared, no `last_state`), a second `Dirty` refusal restores from that base in O(1), and
/// `Request::State` encodes on demand and settles cleanly.
#[test]
fn lazy_snapshot_and_repeated_dirty_refusals_preserve_exact_state_and_held_bytes() {
    let mut worker = Worker::new(limits(4096, 64 * 1024, 1, 1 << 20));
    let initial = opened(&mut worker, 1, None);
    let editor = Editor::join(801, &initial);
    for i in 0..5_usize {
        let u = editor.append_paragraph(&format!("lazy-{i}"));
        assert!(ask(&mut worker, take(1, u)).is_ok());
    }
    let held = &worker.docs[&1];
    assert_eq!((held.since.len(), held.snapshot_since_start), (5, 0));
    assert!(held.last_state.is_none());
    let expected_state = held.doc.state();
    let expected_held_bytes = worker.held_bytes;

    // Two consecutive Dirty refusals: 1st replays only the 5-entry tail and rebases onto
    // `base: settled_state` (`since` cleared, `settled == true`); 2nd restores from `base`
    // in O(1).
    for attempt in 0..2 {
        let rejected = Editor::join(810 + attempt, &expected_state).append_paragraph("rejected");
        refuse_as_too_large(&mut worker, rejected);
        let held = &worker.docs[&1];
        assert_eq!(held.doc.state(), expected_state);
        assert!(held.settled && held.since.is_empty() && held.last_state.is_none());
        assert_eq!(held.base, expected_state);
        assert_eq!(worker.held_bytes, held.state_bytes);
    }
    assert!(worker.held_bytes < expected_held_bytes);

    // Apply `SNAPSHOT_SINCE_GAP` more fast edits: lazy snapshot defers and advances automatically.
    let mut peer_state = expected_state;
    let (mut saw_deferred, mut saw_advanced) = (false, false);
    for i in 0..checkpoint::SNAPSHOT_SINCE_GAP {
        let client = 820 + u64::try_from(i).expect("small index");
        let u = Editor::join(client, &peer_state).append_paragraph(&format!("gap-{i}"));
        assert!(ask(&mut worker, take(1, u)).is_ok());
        let held = &worker.docs[&1];
        let gap = held.since.len() - held.snapshot_since_start;
        assert!(gap < checkpoint::SNAPSHOT_SINCE_GAP);
        saw_deferred |= gap > 0;
        saw_advanced |= held.snapshot_since_start > 5;
        peer_state = held.doc.state();
    }
    assert!(saw_deferred && saw_advanced);

    // One more edit leaves an unsnapshotted tail; `Request::State` encodes on demand and settles.
    let tail_u = Editor::join(999, &peer_state).append_paragraph("tail");
    assert!(ask(&mut worker, take(1, tail_u)).is_ok());
    let pre_state = worker.docs[&1].doc.state();
    let held = &worker.docs[&1];
    assert!(held.snapshot_since_start < held.since.len());
    let Ok(Answer::Bytes(settled_state)) = ask(&mut worker, Request::State(1)) else {
        panic!("state settled");
    };
    assert_eq!(settled_state, pre_state);
    let held = &worker.docs[&1];
    assert!(held.settled && held.since.is_empty() && held.snapshot_since_start == 0);
    assert_eq!(worker.held_bytes, held.state_bytes);
    close(&mut worker, &[1]);
}

/// Verifies `Held::base` is released (`capacity == 0`) as soon as `last_state` is taken,
/// and O(1) rollback works with an empty `base`.
#[test]
fn snapshot_releases_base_and_rollback_works_without_base() {
    let mut worker = Worker::new(limits(16 * 1024, 8 * 1024 * 1024, 2, 16 * 1024 * 1024));
    let initial_body = paragraphs(&["seed-base"]);
    let mut state = opened(&mut worker, 1, Some(initial_body));
    assert_ne!(worker.docs[&1].base, Vec::<u8>::new());
    assert!(worker.docs[&1].last_state.is_none());

    // 1. Advance edits until `take_snapshot` populates `last_state` and frees `Held::base`
    //    (`capacity() == 0`) with an empty tail (`snapshot_since_start == since.len()`).
    for i in 0..checkpoint::SNAPSHOT_SINCE_GAP {
        let client = 1_100 + u64::try_from(i).expect("idx");
        let u = Editor::join(client, &state).append_paragraph(&format!("snap1-{i}"));
        assert!(ask(&mut worker, take(1, u)).is_ok());
        state = worker.docs[&1].doc.state();
        if worker.docs[&1].last_state.is_some() {
            break;
        }
    }
    let held = &worker.docs[&1];
    assert!(
        held.base.is_empty() && held.base.capacity() == 0,
        "base freed once last_state is populated"
    );
    assert!(held.last_state.is_some());
    assert_eq!(held.snapshot_since_start, held.since.len());

    // 2. O(1) rollback (`tail.is_empty()`) when `base` is empty preserves `last_state` and
    //    keeps `base` empty.
    let refused = Editor::join(1_300, &state).append_paragraph("refused");
    refuse_as_too_large(&mut worker, refused);
    let held = &worker.docs[&1];
    assert!(held.base.is_empty() && held.base.capacity() == 0 && held.last_state.is_some());
    assert_eq!(held.doc.state(), state);
    close(&mut worker, &[1]);
}

/// Equal-size `Dirty` restores after re-snapshotting (`new_state_bytes == checkpoint.state_bytes`
/// with non-empty tail and empty `base`) always rebase cleanly (`base: settled_state,
/// since: empty, last_state: None, settled: true`).
#[test]
fn equal_size_dirty_restore_always_rebases_onto_settled_state() {
    let mut worker = Worker::new(limits(16 * 1024, 8 * 1024 * 1024, 1, 16 * 1024 * 1024));
    let mut state = opened(&mut worker, 1, None);
    let editor = Editor::join(1_400, &state);
    for i in 0..=(2 * checkpoint::SNAPSHOT_SINCE_GAP) {
        let u = editor.append_paragraph(&format!("snap-{i}"));
        assert!(ask(&mut worker, take(1, u)).is_ok());
    }
    state = worker.docs[&1].doc.state();
    let held = &worker.docs[&1];
    assert!(held.base.is_empty() && held.last_state.is_some());
    assert!(
        held.since.len() > held.snapshot_since_start,
        "non-empty tail after re-snapshot"
    );
    let expected_state_bytes = held.state_bytes;

    let refused_tail = Editor::join(1_900, &state).append_paragraph("refused-tail");
    refuse_as_too_large(&mut worker, refused_tail);
    let held = &worker.docs[&1];
    assert_eq!(held.state_bytes, expected_state_bytes, "equal-size restore");
    assert_eq!(held.base, state, "rebased onto settled_state");
    assert!(held.since.is_empty() && held.since_bytes == 0);
    assert!(held.last_state.is_none() && held.settled);
    assert_eq!(worker.held_bytes, held.state_bytes);
    close(&mut worker, &[1]);
}
