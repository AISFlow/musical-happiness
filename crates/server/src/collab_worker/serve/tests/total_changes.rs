//! The cap on the changes of a whole document: what it refuses as a document is opened and
//! as an update is taken, and what it leaves of the updates logged past it.

use fvoci_collab::testing::Editor;

use super::super::*;
use super::{ask, close, counted, limits, open, paragraphs, refusal, retake, take};

/// Whole-document `total_changes` cap is enforced consistently across `Source::Body`
/// (`DocumentTooLarge`) and `Source::State` (`Unappliable` so the server remakes cleanly).
#[test]
fn total_changes_limit_refuses_source_body_and_source_state() {
    let mut worker = Worker::new(limits(64 * 1024, 2 * 1024 * 1024, 4, 8 * 1024 * 1024));
    assert_eq!(
        worker.update_limits.total_changes,
        Some(MAX_TOTAL_CHANGES),
        "default worker enables MAX_TOTAL_CHANGES"
    );
    let two_paras = paragraphs(&["one", "two"]);
    let baseline = counted(&two_paras);
    worker.update_limits.total_changes = Some(baseline.counts.changes - 1);

    assert_eq!(
        refusal(ask(&mut worker, open(1, Some(two_paras)))),
        Some(Refusal::DocumentTooLarge),
        "Source::Body over total_changes refused"
    );
    assert_eq!(worker.held_bytes, 0);

    assert_eq!(
        refusal(ask(
            &mut worker,
            Request::Open {
                doc: 2,
                source: Source::State(baseline.state),
                share: Share::Kept,
            },
        )),
        Some(Refusal::Unappliable),
        "Source::State over total_changes refused"
    );
    assert_eq!(worker.held_bytes, 0);
}

/// Live `Request::Take` accepts up to `total_changes`, refuses past it with
/// `DocumentTooLarge`, and rolls back cleanly preserving body and `held_bytes`.
#[test]
fn total_changes_limit_refuses_live_take_and_preserves_document() {
    let mut worker = Worker::new(limits(64 * 1024, 2 * 1024 * 1024, 4, 8 * 1024 * 1024));
    let two_paras = paragraphs(&["one", "two"]);
    let baseline = counted(&two_paras);
    let no_total = UpdateLimits {
        total_changes: None,
        ..worker.settle_limits()
    };
    let probe_update = Editor::join(901, &baseline.state).append_paragraph("added");
    let probe_after = fvoci_collab::take_update(
        &fvoci_collab::from_state(&baseline.state, &no_total)
            .expect("open")
            .doc,
        &probe_update,
        &no_total,
    )
    .expect("probe");
    worker.update_limits.total_changes = Some(probe_after.changes);

    let Ok(Answer::Opened {
        state: Some(initial),
        changes: opened_changes,
        ..
    }) = ask(&mut worker, open(3, Some(two_paras)))
    else {
        panic!("opened doc 3");
    };
    assert_eq!(opened_changes, baseline.counts.changes);

    let ok_update = Editor::join(901, &initial).append_paragraph("fits");
    let Ok(Answer::Taken {
        changes: after_first,
        ..
    }) = ask(&mut worker, take(3, ok_update.clone()))
    else {
        panic!("update reaching exact total_changes succeeds");
    };
    assert_eq!(after_first, probe_after.changes);

    // Keep doc 3 unsettled (with non-empty `since`) so the refused `Take` exercises
    // `install_settled_restore` (`restore_limits.total_changes == None`).
    assert!(
        !worker.docs[&3].settled && !worker.docs[&3].since.is_empty(),
        "doc 3 is unsettled before rollback"
    );
    let body_at_cap = ask(&mut worker, Request::Body(3)).expect("body at cap");
    let ed2 = Editor::join(902, &initial);
    ed2.receive(&ok_update);
    let over_update = ed2.append_paragraph("overflows");
    assert_eq!(
        refusal(ask(&mut worker, take(3, over_update))),
        Some(Refusal::DocumentTooLarge),
        "update past total_changes refused"
    );
    assert_eq!(
        ask(&mut worker, Request::Body(3)).expect("body preserved"),
        body_at_cap
    );
    close(&mut worker, &[3]);
}

/// Logged updates replayed via `Request::Retake` are not discarded when crossing a
/// lowered `total_changes` cap, and `Request::State` transitions such a document cleanly
/// to `Answer::Remake` while keeping `Request::Body` intact for lossless projection.
#[test]
fn retake_and_state_settle_preserve_logged_updates_past_total_changes() {
    let mut worker = Worker::new(limits(64 * 1024, 2 * 1024 * 1024, 4, 8 * 1024 * 1024));
    let body = paragraphs(&["one"]);
    let baseline = counted(&body);
    worker.update_limits.total_changes = Some(baseline.counts.changes);

    let Ok(Answer::Opened { .. }) = ask(
        &mut worker,
        Request::Open {
            doc: 1,
            source: Source::State(baseline.state.clone()),
            share: Share::Kept,
        },
    ) else {
        panic!("stored state at cap opens");
    };
    let logged = Editor::join(905, &baseline.state).append_paragraph("logged after cap");
    let Ok(Answer::Taken {
        changes: after_retake,
        ..
    }) = ask(&mut worker, retake(1, logged))
    else {
        panic!("Retake accepts logged update past total_changes");
    };
    assert!(after_retake > baseline.counts.changes);

    // Settling via `Request::State` hits `settle_limits().total_changes` and asks for
    // lossless `Answer::Remake` while keeping `Request::Body` readable.
    assert_eq!(ask(&mut worker, Request::State(1)), Ok(Answer::Remake));
    let Ok(Answer::Body(Some(projected))) = ask(&mut worker, Request::Body(1)) else {
        panic!("body remains readable for lossless remake");
    };
    let projected_text = String::from_utf8(projected).expect("utf8");
    assert!(
        projected_text.contains("logged after cap"),
        "replayed update preserved in body: {projected_text}"
    );
    close(&mut worker, &[1]);
}
