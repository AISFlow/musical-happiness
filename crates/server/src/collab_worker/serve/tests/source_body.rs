//! A document opened from a body: it answers the counted state and takes updates at
//! once, and says how many clients wrote it.

use fvoci_collab::testing::Editor;
use serde_json::json;

use super::super::*;
use super::{ask, close, document, limits, open, refusal, take};

/// Opening a `Source::Body` with rich marked content populates exact counted state via
/// `BodyDoc::from_body_counted`, serves the first `Take` on the prefilled incremental
/// cache without re-encoding, and rejects bodies whose encoded state exceeds `state_bytes`.
#[test]
fn open_source_body_returns_counted_state_and_takes_immediately() {
    let body_json = document(&json!([
        {"type": "paragraph", "content": [
            {"type": "text", "text": "hello ", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "world", "marks": [
                {"type": "link", "attrs": {"href": "https://example.com"}}
            ]}
        ]},
        {"type": "image", "attrs": {"fileId": "file-1", "alt": "pic"}}
    ]));

    let mut worker = Worker::new(limits(4096, 64 * 1024, 2, 128 * 1024));
    let Ok(Answer::Opened {
        state: Some(state),
        state_bytes,
        clients,
        changes,
        client_changes,
        steps_ahead,
    }) = ask(&mut worker, open(1, Some(body_json.clone())))
    else {
        panic!("expected Opened with initial state");
    };
    assert_eq!(state_bytes, u64::try_from(state.len()).expect("len"));
    assert_eq!(clients, 1);
    let expected = fvoci_collab::state_counts(&state).expect("counts");
    assert_eq!(changes, expected.changes);
    assert_eq!(client_changes, expected.client_changes);
    assert_eq!(steps_ahead, expected.steps_ahead);
    assert_eq!(worker.held_bytes, state_bytes);

    let editor = Editor::join(901, &state);
    let update = editor.append_paragraph("first live edit");
    let Ok(Answer::Taken { repair, remake, .. }) = ask(&mut worker, take(1, update)) else {
        panic!("first take succeeded");
    };
    assert!(repair.is_none());
    assert!(!remake);
    let held = &worker.docs[&1];
    assert_eq!(held.doc.file_ids(), vec!["file-1".to_owned()]);
    assert!(
        held.last_state.is_none(),
        "first edit used prefilled cache without full state re-encode"
    );

    // Tiny `state_bytes` limit rejects an oversized `Source::Body` before holding it.
    let mut tight = Worker::new(Limits {
        body_bytes: 64 * 1024,
        ..limits(4096, 8, 2, 128 * 1024)
    });
    assert_eq!(
        refusal(ask(&mut tight, open(2, Some(body_json)))),
        Some(Refusal::DocumentTooLarge),
        "oversized body state refused"
    );
    assert_eq!(tight.held_bytes, 0);

    // An unvalidated stored body with >53-bit integer attrs returns a clean refusal instead
    // of panicking inside the worker.
    let over_53 = (1_i64 << 53) + 1;
    let bad_attr_json = document(&json!([{"type": "heading", "attrs": {"level": over_53}}]));
    assert_eq!(
        refusal(ask(&mut worker, open(3, Some(bad_attr_json)))),
        Some(Refusal::Unreadable),
        "unreadable stored body refused"
    );
}

/// Multi-client `Source::Body` (`> MAX_CLIENT_CHANGES / 4` changes) reports its actual
/// split `clients > 1` count in `Answer::Opened`.
#[test]
fn multi_client_source_body_reports_actual_client_count() {
    let mut worker = Worker::new(limits(16 * 1024, 8 * 1024 * 1024, 1, 16 * 1024 * 1024));
    let marked_para = json!({
        "type": "paragraph",
        "content": [
            {"type": "text", "text": "a", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "b", "marks": [{"type": "italic"}]},
        ],
    });
    let split_body = document(&json!(vec![marked_para; 22_000]));
    let Ok(Answer::Opened { clients, .. }) = ask(&mut worker, open(1, Some(split_body))) else {
        panic!("opened multi-client body");
    };
    assert_eq!(clients, 2, "split body reports actual client count");
    close(&mut worker, &[1]);
}
