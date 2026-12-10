//! The mark of an inline comment's anchor that the server writes for who may only comment
//! ([`BodyDoc::anchor_update`]): it marks the range two relative positions of the Y
//! library hold, as the editor's binding makes them, follows what others typed since,
//! goes around another thread's mark, and marks nothing where the text is no longer what
//! the quote says, or where an end would split a letter written in two UTF-16 units.

use fvoci_collab::yrs::updates::decoder::Decode as _;
use fvoci_collab::yrs::updates::encoder::Encode as _;
use fvoci_collab::yrs::{
    Assoc, Doc, OffsetKind, Options, ReadTxn as _, StickyIndex, Transact as _, Update,
    XmlFragment as _, XmlOut,
};
use fvoci_collab::{
    BodyDoc, FIELD, MAX_CLIENT_CHANGES, MAX_CLIENTS, MAX_TOTAL_CHANGES, PLACING_STEPS,
    READING_STEPS, UpdateLimits,
};
use fvoci_model::{BODY_MAX_BYTES, Body};
use serde_json::{Value, json};

const LIMITS: UpdateLimits = UpdateLimits {
    update_bytes: 64 * 1024,
    state_bytes: 16 * 1024 * 1024,
    body_bytes: BODY_MAX_BYTES,
    placing_steps: Some(PLACING_STEPS),
    clients: Some(MAX_CLIENTS),
    client_changes: Some(MAX_CLIENT_CHANGES),
    total_changes: Some(MAX_TOTAL_CHANGES),
    reading_steps: Some(READING_STEPS),
};

const THREAD: &str = "019b0000-0000-7000-8000-000000000001";
const OTHER: &str = "019b0000-0000-7000-8000-000000000002";

fn doc_of(content: &Value) -> BodyDoc {
    let body = Body::parse(json!({"type": "doc", "content": content}))
        .expect("a body")
        .expect("not empty");
    BodyDoc::from_body(Some(&body))
}

fn text(letters: &str) -> Value {
    json!({"type": "text", "text": letters})
}

fn commented(letters: &str, thread: &str) -> Value {
    json!({"type": "text", "text": letters,
        "marks": [{"type": "inlineComment", "attrs": {"threadId": thread}}]})
}

fn paragraph(content: &[Value]) -> Value {
    json!({"type": "paragraph", "content": content})
}

/// The relative position, version 1, of `index` (in UTF-16 units, as the editor counts)
/// in the text of the `block`th paragraph, as the editor's binding makes one
/// (`createRelativePositionFromTypeIndex`).
fn position(doc: &BodyDoc, block: u32, index: u32) -> Vec<u8> {
    let mirror = Doc::with_options(Options {
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    let state = Update::decode_v1(&doc.state()).expect("a state");
    mirror.transact_mut().apply_update(state).expect("applied");
    let root = mirror.get_or_insert_xml_fragment(FIELD);
    let txn = mirror.transact();
    let Some(XmlOut::Element(line)) = root.get(&txn, block) else {
        panic!("no paragraph {block}");
    };
    let Some(XmlOut::Text(letters)) = line.get(&txn, 0) else {
        panic!("no text in paragraph {block}");
    };
    let at = XmlOut::Text(letters).as_ptr();
    StickyIndex::at(&txn, at, index, Assoc::After)
        .expect("a position")
        .encode_v1()
}

/// The paragraphs of a document's body, as JSON.
fn lines(doc: &BodyDoc) -> Value {
    let body = doc.body().expect("a body").expect("not empty");
    serde_json::to_value(body).expect("JSON")["content"].clone()
}

/// Takes `update` into `doc`, as the worker does.
fn taken(doc: &BodyDoc, update: &[u8]) -> BodyDoc {
    let changed = doc.take(update, &LIMITS).expect("the update is taken");
    assert!(changed.repair.update.is_none(), "nothing to repair");
    changed.doc
}

#[test]
fn the_range_is_marked_across_its_lines() {
    let doc = doc_of(&json!([
        paragraph(&[text("Confirm rollout safety")]),
        paragraph(&[text("before Friday please")]),
    ]));
    let (start, end) = (position(&doc, 0, 8), position(&doc, 1, 6));
    let update =
        BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "rollout safety before")
            .expect("read")
            .expect("an update");
    assert_eq!(
        lines(&taken(&doc, &update)),
        json!([
            paragraph(&[text("Confirm "), commented("rollout safety", THREAD)]),
            paragraph(&[commented("before", THREAD), text(" Friday please")]),
        ])
    );
}

#[test]
fn what_others_typed_before_moves_the_range_with_its_text() {
    let doc = doc_of(&json!([paragraph(&[text("Confirm rollout safety")])]));
    let (start, end) = (position(&doc, 0, 8), position(&doc, 0, 22));
    // Another editor types at the start of the line after the range was chosen.
    let typed = {
        let mirror = Doc::with_client_id(7);
        let state = Update::decode_v1(&doc.state()).expect("a state");
        mirror.transact_mut().apply_update(state).expect("applied");
        let seen = mirror.transact().state_vector();
        let root = mirror.get_or_insert_xml_fragment(FIELD);
        let mut txn = mirror.transact_mut();
        let Some(XmlOut::Element(line)) = root.get(&txn, 0) else {
            panic!("no paragraph");
        };
        let Some(XmlOut::Text(letters)) = line.get(&txn, 0) else {
            panic!("no text");
        };
        fvoci_collab::yrs::Text::insert(&letters, &mut txn, 0, "Please ");
        drop(txn);
        mirror.transact().encode_diff_v1(&seen)
    };
    let doc = taken(&doc, &typed);
    let update = BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "rollout safety")
        .expect("read")
        .expect("an update");
    assert_eq!(
        lines(&taken(&doc, &update)),
        json!([paragraph(&[
            text("Please Confirm "),
            commented("rollout safety", THREAD)
        ])])
    );
}

#[test]
fn another_threads_mark_stays_whole() {
    let doc = doc_of(&json!([paragraph(&[
        text("the "),
        commented("key", OTHER),
        text(" assumption")
    ])]));
    let (start, end) = (position(&doc, 0, 0), position(&doc, 0, 18));
    let update = BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "the key assumption")
        .expect("read")
        .expect("an update");
    assert_eq!(
        lines(&taken(&doc, &update)),
        json!([paragraph(&[
            commented("the ", THREAD),
            commented("key", OTHER),
            commented(" assumption", THREAD)
        ])])
    );
    let (start, end) = (position(&doc, 0, 4), position(&doc, 0, 7));
    let all_theirs =
        BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "key").expect("read");
    assert!(all_theirs.is_none(), "nothing of the range is unmarked");
}

#[test]
fn text_that_is_not_the_quote_is_not_marked() {
    let doc = doc_of(&json!([paragraph(&[text("Confirm rollout safety")])]));
    let (start, end) = (position(&doc, 0, 8), position(&doc, 0, 22));
    let changed =
        BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "rollback plan").expect("read");
    assert!(changed.is_none(), "the text says something else");
    let shrunk = BodyDoc::anchor_update(&doc.state(), &start, &end, THREAD, "rollout and safety")
        .expect("read");
    assert!(shrunk.is_some(), "what was deleted since may be missing");
    let backwards =
        BodyDoc::anchor_update(&doc.state(), &end, &start, THREAD, "rollout safety").expect("read");
    assert!(backwards.is_none(), "the end before the start");
    let unread = BodyDoc::anchor_update(&doc.state(), &[0xff], &end, THREAD, "rollout safety")
        .expect("read");
    assert!(unread.is_none(), "a position that does not read");
}

/// A crafted position between the two halves of an emoji marks nothing, at either end:
/// marking there would split the letter, and every editor would show it broken. Ends
/// around the whole letter mark it.
#[test]
fn an_end_inside_a_letter_of_two_units_marks_nothing() {
    let doc = doc_of(&json!([paragraph(&[text("ab\u{1F600}cd")])]));
    let state = doc.state();
    let (before, inside, after) = (
        position(&doc, 0, 2),
        position(&doc, 0, 3),
        position(&doc, 0, 4),
    );
    let from_inside =
        BodyDoc::anchor_update(&state, &inside, &position(&doc, 0, 5), THREAD, "\u{FFFD}c")
            .expect("read");
    assert!(from_inside.is_none(), "a start inside the letter");
    let to_inside =
        BodyDoc::anchor_update(&state, &position(&doc, 0, 0), &inside, THREAD, "ab\u{FFFD}")
            .expect("read");
    assert!(to_inside.is_none(), "an end inside the letter");
    let whole = BodyDoc::anchor_update(&state, &before, &after, THREAD, "\u{1F600}")
        .expect("read")
        .expect("the whole letter is marked");
    assert_eq!(
        lines(&taken(&doc, &whole)),
        json!([paragraph(&[
            text("ab"),
            commented("\u{1F600}", THREAD),
            text("cd")
        ])])
    );
}
