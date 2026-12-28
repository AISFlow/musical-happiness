//! What the server calls: an update taken whole or not at all, a stored state opened,
//! and the limits each is held to.

mod support;

use fvoci_collab::testing::{Editor, copy_of, to_body, with_update};
use fvoci_collab::{
    BodyDoc, BodyTakeError, FIELD, READING_STEPS, TakeError, Taken, TakenInPlace, UpdateError,
    UpdateLimits, from_body, from_state, new_doc, reading_steps, same_state, state_counts,
    state_of, take_update,
};
use fvoci_model::BodyError;
use serde_json::{Value, json};
use support::random::{self, Random};
use support::wire::{Change, Content, Id, Parent, Run, Update, value};
use support::{ROOMY, body_of, json_of};
use yrs::updates::decoder::Decode as _;
use yrs::{
    Array, ArrayPrelim, ArrayRef, Doc, MapPrelim, ReadTxn, Transact, TransactionMut, Xml,
    XmlElementPrelim, XmlFragment, XmlFragmentRef, XmlOut, XmlTextPrelim,
};

fn paragraphs(texts: &[&str]) -> Value {
    let content: Vec<Value> = texts
        .iter()
        .map(|text| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]}))
        .collect();
    json!({"type": "doc", "content": content})
}

/// What a client that holds `doc` sends after it writes into the root with `write`.
fn edit(doc: &Doc, write: impl FnOnce(&mut TransactionMut<'_>, &XmlFragmentRef)) -> Vec<u8> {
    let client = copy_of(doc).expect("the document can be read again");
    let before = client.transact().state_vector();
    {
        let root = client.get_or_insert_xml_fragment(FIELD);
        let mut txn = client.transact_mut();
        write(&mut txn, &root);
    }
    client.transact().encode_diff_v1(&before)
}

/// The update of a paragraph appended with `text`.
fn appended(doc: &Doc, text: &str) -> Vec<u8> {
    edit(doc, |txn, root| {
        let paragraph = root.push_back(txn, XmlElementPrelim::empty("paragraph"));
        paragraph.push_back(txn, XmlTextPrelim::new(text));
    })
}

/// The update of a list item appended at the root, which the document may not hold.
fn stray_entry(doc: &Doc) -> Vec<u8> {
    edit(doc, |txn, root| {
        let entry = root.push_back(txn, XmlElementPrelim::empty("listItem"));
        let paragraph = entry.push_back(txn, XmlElementPrelim::empty("paragraph"));
        paragraph.push_back(txn, XmlTextPrelim::new("stray"));
    })
}

/// The limits of [`ROOMY`], but for what `change` says.
fn roomy_but(change: impl FnOnce(&mut UpdateLimits)) -> UpdateLimits {
    let mut limits = ROOMY;
    change(&mut limits);
    limits
}

/// How many bytes the body of these paragraphs has.
fn size_of(texts: &[&str]) -> usize {
    let body = serde_json::to_vec(&paragraphs(texts));
    body.expect("JSON").len()
}

/// How many changes a state holds.
fn changes_of(state: &[u8]) -> u64 {
    state_counts(state).expect("counts").changes
}

/// The update of one client's first changes.
fn sent(client: u64, changes: Vec<Change>) -> Vec<u8> {
    Update::of(client, 0, changes).bytes()
}

/// The update of the first changes of each client, and of what is deleted.
fn sent_by(clients: Vec<(u64, Vec<Change>)>, deleted: Vec<(u64, Vec<Id>)>) -> Vec<u8> {
    let runs = clients.into_iter().map(|(client, changes)| Run {
        client,
        clock: 0,
        changes,
    });
    let runs = runs.collect();
    Update { runs, deleted }.bytes()
}

/// A change that says it was made between these two.
fn between(left: Option<Id>, right: Option<Id>, content: Content) -> Change {
    Change::Item {
        left,
        right,
        parent: Parent::body(),
        key: None,
        content,
    }
}

/// The paragraph that a client begins the body with, and the text in it, as two blocks
/// that the library squashes when it reads them back: a state that is not canonical.
fn two_blocks_of_text() -> Vec<u8> {
    let changes = vec![
        Change::under(Parent::body(), Content::element("paragraph")),
        Change::under(Parent::Change((7, 0)), Content::xml_text()),
        Change::under(Parent::Change((7, 1)), Content::text("ab")),
        Change::after((7, 3), Content::text("cd")),
    ];
    sent(7, changes)
}

/// A document opened from its state, with what the server keeps of it.
struct Held {
    doc: BodyDoc,
    state: Vec<u8>,
}

impl Held {
    fn open(state: Vec<u8>, limits: &UpdateLimits) -> Self {
        let doc = BodyDoc::from_state(&state, limits).expect("opened").doc;
        Self { doc, state }
    }

    fn take(self, update: &[u8], limits: &UpdateLimits) -> Result<TakenInPlace, BodyTakeError> {
        let changes = changes_of(&self.state);
        let doc = self.doc;
        doc.take_in_place(Some(&self.state), changes, update, limits)
    }
}

#[test]
fn an_update_that_leaves_a_body_is_taken_as_it_is() {
    let doc = from_body(&body_of(&paragraphs(&["first"])));
    let before = state_of(&doc);
    let taken = take_update(&doc, &appended(&doc, "second"), &ROOMY).expect("taken");
    let both = paragraphs(&["first", "second"]);
    assert_eq!(json_of(taken.repair.body.as_ref()), both);
    assert_eq!((taken.repair.deleted, &taken.repair.update), (0, &None));
    assert_eq!(to_body(&taken.doc), Ok(taken.repair.body.clone()));
    assert_eq!(state_of(&doc), before, "the document given is as it was");
}

#[test]
fn an_update_that_leaves_no_body_is_taken_repaired_with_the_deletions() {
    let doc = from_body(&body_of(&paragraphs(&["kept"])));
    let before = state_of(&doc);
    let update = stray_entry(&doc);
    let taken = take_update(&doc, &update, &ROOMY).expect("taken, repaired");
    assert_eq!(json_of(taken.repair.body.as_ref()), paragraphs(&["kept"]));
    assert_eq!(taken.repair.deleted, 1);
    assert_eq!(to_body(&taken.doc), Ok(taken.repair.body.clone()));
    assert_eq!(state_of(&doc), before, "the document given is as it was");
    // An editor that sent the update, or took it, holds the same body once it is
    // given the deletions.
    let editor = with_update(&doc, &update, &ROOMY).expect("the update alone");
    let deletions = taken.repair.update.expect("the deletions");
    let editor = with_update(&editor, &deletions, &ROOMY).expect("the deletions");
    assert_eq!(to_body(&editor), Ok(taken.repair.body));
}

#[test]
fn a_refused_update_leaves_the_document_as_it_was() {
    let doc = from_body(&body_of(&paragraphs(&["first"])));
    let before = state_of(&doc);
    // No update at all, and one past the limit of size.
    let refused = take_update(&doc, &[1, 2, 3], &ROOMY);
    assert!(
        matches!(refused, Err(TakeError::Update(UpdateError::Unreadable(_)))),
        "{refused:?}"
    );
    let update = appended(&doc, "second");
    let tight = roomy_but(|it| it.update_bytes = update.len() - 1);
    assert!(matches!(
        take_update(&doc, &update, &tight),
        Err(TakeError::Update(UpdateError::TooLarge { .. }))
    ));
    // A value put straight into the root, with a list that has no entries: no repair
    // mends a root that holds a value, as there is no node to delete in its place.
    let unmendable = edit(&doc, |txn, root| {
        let values: &ArrayRef = root.as_ref();
        values.push_back(txn, 7);
        root.push_back(txn, XmlElementPrelim::empty("bulletList"));
    });
    assert_eq!(
        take_update(&doc, &unmendable, &ROOMY).map(|_| ()),
        Err(TakeError::Body(BodyError::InvalidNode {
            path: String::new(),
            problem: "the root holds something that is neither a node nor a text",
        }))
    );
    assert_eq!(state_of(&doc), before, "the document given is as it was");
}

#[test]
fn a_body_past_its_limit_is_refused() {
    let doc = from_body(&body_of(&paragraphs(&["first"])));
    let update = appended(&doc, "second");
    let size = size_of(&["first", "second"]);
    let exact = roomy_but(|it| it.body_bytes = size);
    assert!(take_update(&doc, &update, &exact).is_ok(), "at the limit");
    // A repaired body is held to it as well.
    let stray = stray_entry(&doc);
    for (update, size) in [(update, size), (stray, size_of(&["first"]))] {
        let limit = size - 1;
        let tight = roomy_but(|it| it.body_bytes = limit);
        let refused = take_update(&doc, &update, &tight).map(|_| ());
        assert_eq!(refused, Err(TakeError::BodyTooLarge { size, limit }));
    }
}

#[test]
fn a_stored_state_is_opened_as_an_update_to_an_empty_document_is_taken() {
    let doc = from_body(&body_of(&paragraphs(&["first", "second"])));
    let state = state_of(&doc);
    // A state may be larger than an update.
    let limits = roomy_but(|it| it.update_bytes = 1);
    let opened = from_state(&state, &limits).expect("opened");
    assert_eq!(state_of(&opened.doc), state);
    let both = paragraphs(&["first", "second"]);
    assert_eq!(json_of(opened.repair.body.as_ref()), both);
    let small = roomy_but(|it| it.state_bytes = state.len() - 1);
    assert!(matches!(
        from_state(&state, &small),
        Err(TakeError::Update(UpdateError::DocumentTooLarge { .. }))
    ));
    // The state of an empty document is no body.
    let empty = from_state(&state_of(&new_doc()), &ROOMY).expect("opened");
    assert_eq!(empty.repair.body, None);
    assert!(empty.doc.transact().get_xml_fragment(FIELD).is_some());
}

/// A repaired document is held to the limit of the state as well: the deletions of a
/// repair add to it.
#[test]
fn a_repaired_document_past_the_limit_of_its_state_is_refused() {
    let doc = from_body(&body_of(&paragraphs(&["first"])));
    let stray = stray_entry(&doc);
    let with = with_update(&doc, &stray, &ROOMY).expect("taken as it is");
    let taken = take_update(&doc, &stray, &ROOMY).expect("taken, repaired");
    let (unrepaired, repaired) = (state_of(&with).len(), state_of(&taken.doc).len());
    assert!(repaired > unrepaired, "{repaired} > {unrepaired}");
    let tight = roomy_but(|it| it.state_bytes = unrepaired);
    assert!(matches!(
        take_update(&doc, &stray, &tight),
        Err(TakeError::Update(UpdateError::DocumentTooLarge { .. }))
    ));
}

/// What a document is rebuilt from, and what it then is.
struct RollbackPoint {
    base: Vec<u8>,
    since: Vec<Vec<u8>>,
    state: Vec<u8>,
    changes: u64,
}

impl RollbackPoint {
    /// The document rebuilt from `base` and `since`, which is `state` byte for byte.
    fn rebuilt(&self, context: &str) -> BodyDoc {
        let rebuilt = BodyDoc::rebuild(&self.base, &self.since).expect("rebuild succeeds");
        let state = rebuilt.state();
        assert_eq!(state, self.state, "{context}: rebuilt state differs");
        rebuilt
    }

    /// Applies an arbitrary random or crafted update in place that is refused, then
    /// rebuilds when `Dirty`: the state is 100% byte-for-byte that of before.
    fn refuse(&self, doc: BodyDoc, update: &[u8], limits: &UpdateLimits, context: &str) -> BodyDoc {
        match doc.take_in_place(Some(&self.state), self.changes, update, limits) {
            Ok(unexpected) => panic!("{context}: expected refusal, got Ok ({unexpected:?})"),
            Err(BodyTakeError::Untouched { doc, .. }) => {
                assert_eq!(
                    doc.state(),
                    self.state,
                    "{context}: untouched state differs"
                );
                doc
            }
            Err(BodyTakeError::Dirty(_)) => self.rebuilt(context),
        }
    }
}

/// Across random documents and sequences of accepted edits (including repairs and table
/// mends), every rejected update — whether refused before mutation (`Untouched`) or
/// after mutation (`Dirty`, rebuilt from `base` + `since`) — leaves the document state
/// byte-for-byte identical to before the rejected update.
#[test]
fn random_refused_in_place_updates_rebuild_to_exact_prior_bytes() {
    for seed in 1..=40_u64 {
        let mut rng = Random::new(seed);
        let initial = body_of(&random::document(&mut rng));
        let mut doc = BodyDoc::from_body(Some(&initial));
        let base = doc.state();
        let mut point = RollbackPoint {
            state: base.clone(),
            changes: changes_of(&base),
            base,
            since: Vec::new(),
        };
        for step in 0..5_u64 {
            let at = format!("seed {seed} step {step}");
            let editor = Editor::join(100 + step, &point.state);
            let update = match rng.below(4) {
                0 => editor.append_paragraph(&format!("seed-{seed}-step-{step}")),
                1 => editor.append_element("nothing-a-body-has"),
                2 => editor.delete_last(),
                _ => editor.append_mention("01930000-0000-7000-8000-00000000c001"),
            };
            // Reference copy-based take must agree with in-place take.
            let ref_doc = from_state(&point.state, &ROOMY).expect("ref").doc;
            let expected = take_update(&ref_doc, &update, &ROOMY).expect("ref taken");
            let changed = doc.take_in_place(Some(&point.state), point.changes, &update, &ROOMY);
            let changed = changed.expect("in-place taken");
            let state = changed.state.unwrap_or_else(|| changed.doc.state());
            assert_eq!(state, expected.state, "{at}: state");
            assert_eq!(changed.state_bytes, state.len(), "{at}: state_bytes");
            let body = changed.doc.body().expect("in-place body");
            assert_eq!(body, expected.repair.body, "{at}: body");
            let files = expected.repair.body.as_ref();
            let files = files.map_or_default(fvoci_model::Body::file_ids);
            assert_eq!(changed.doc.file_ids(), files, "{at}: file_ids");
            let repair = changed.repair.update;
            assert_eq!(repair, expected.repair.update, "{at}: repair");
            if state != point.state || repair.is_some() {
                point.since.push(update);
                point.since.extend(repair);
                point.state = state;
                point.changes = changed.changes;
            }
            doc = exercise_refusals(changed.doc, &mut rng, seed, step, &point);
        }
    }
}

/// Refuses each kind of update once: before it is applied (`Untouched`), and after
/// (`Dirty`).
fn exercise_refusals(
    mut doc: BodyDoc,
    rng: &mut Random,
    seed: u64,
    step: u64,
    point: &RollbackPoint,
) -> BodyDoc {
    let at = |what: &str| format!("seed {seed} step {step} {what}");
    // 1. Pre-apply refusal (Untouched): random unreadable bytes and gap update.
    let junk_len = 1 + rng.below(32);
    let junk = rng.bytes(junk_len);
    let ref_doc = from_state(&point.state, &ROOMY).expect("ref").doc;
    if take_update(&ref_doc, &junk, &ROOMY).is_err() {
        doc = point.refuse(doc, &junk, &ROOMY, &at("random bytes"));
    }
    let paragraph = |parent| vec![Change::under(parent, Content::element("paragraph"))];
    let gap = Update::of(9_000 + seed, 5, paragraph(Parent::body())).bytes();
    doc = point.refuse(doc, &gap, &ROOMY, &at("missing changes"));

    // 2. Post-apply refusals (Dirty -> rebuild from base + since):
    //    unexpected root, state_bytes too small, body_bytes too small, and
    //    unrepairable root value.
    let client = seed * 10 + step;
    let other = Parent::Root(b"other".to_vec());
    let bad_root = sent(20_000 + client, paragraph(other));
    doc = match doc.take_in_place(Some(&point.state), point.changes, &bad_root, &ROOMY) {
        Err(BodyTakeError::Dirty(TakeError::Update(UpdateError::UnexpectedRoot(_)))) => {
            point.rebuilt(&at("bad_root"))
        }
        other => panic!("{}, got {other:?}", at("expected Dirty(UnexpectedRoot)")),
    };
    let probe = Editor::join(30_000 + seed, &point.state);
    let grown = probe.append_paragraph("too large for tight limit");
    let tight_state = roomy_but(|it| it.state_bytes = point.state.len());
    doc = point.refuse(doc, &grown, &tight_state, &at("tight state_bytes"));
    let tight_body = roomy_but(|it| it.body_bytes = 1);
    doc = point.refuse(doc, &grown, &tight_body, &at("tight body_bytes"));
    let seven = Content::values(vec![value::whole(7)]);
    let seven = vec![Change::under(Parent::body(), seven)];
    let root_value = sent(40_000 + client, seven);
    point.refuse(doc, &root_value, &ROOMY, &at("unrepairable root value"))
}

fn two_by_two_table_body() -> Value {
    let cell = json!({"type": "tableCell", "content": [{"type": "paragraph"}]});
    let row = json!({"type": "tableRow", "content": [cell.clone(), cell]});
    json!({"type": "doc", "content": [{"type": "table", "content": [row.clone(), row]}]})
}

/// An update that BOTH pushes reading steps past `READING_STEPS` AND leaves a broken
/// table grid (needing in-place `Mend::Pad` + `Mend::Spans` without `copy_of`) is
/// accepted, mended in place, and marked for remake, and remaking from its body takes 0
/// reading steps.
#[test]
fn table_mend_past_reading_steps_is_taken_in_place_and_marked_for_remake() {
    const TYPIST: u64 = 7;
    const CHILDREN: u64 = 20_000;
    let served = UpdateLimits {
        update_bytes: 64 * 1024,
        state_bytes: 16 * 1024 * 1024,
        body_bytes: fvoci_model::BODY_MAX_BYTES,
        placing_steps: Some(fvoci_collab::PLACING_STEPS),
        clients: Some(fvoci_collab::MAX_CLIENTS),
        client_changes: Some(fvoci_collab::MAX_CLIENT_CHANGES),
        total_changes: Some(fvoci_collab::MAX_TOTAL_CHANGES),
        reading_steps: Some(READING_STEPS),
    };
    let uncounted = UpdateLimits {
        update_bytes: usize::MAX,
        state_bytes: usize::MAX,
        placing_steps: None,
        clients: None,
        client_changes: None,
        total_changes: None,
        reading_steps: None,
        ..served
    };
    let doc = from_body(&body_of(&two_by_two_table_body()));
    let paragraph = || Content::element("paragraph");
    let typed = (0..CHILDREN).map(|clock| match clock.checked_sub(1) {
        None => Change::under(Parent::body(), paragraph()),
        Some(before) => Change::after((TYPIST, before), paragraph()),
    });
    let typed = sent(TYPIST, typed.collect());
    let base = take_update(&doc, &typed, &uncounted).expect("table + typed paragraphs");
    let base = state_of(&base.doc);

    // One update from a concurrent editor adds a 1-cell row to the 2-column table
    // (needing Mend::Pad!) while also adding enough walking changes to exceed
    // READING_STEPS.
    let short_row = Editor::join(200, &base).add_table_row(1);
    let last = Some((TYPIST, CHILDREN - 1));
    let walkers =
        (0..READING_STEPS / CHILDREN + 5).map(|_| between(None, last, Content::Deleted(1)));
    let walkers = sent(1_u64 << 40, walkers.collect());
    let combined = yrs::merge_updates_v1([&short_row, &walkers]).expect("merged");

    let changed = Held::open(base, &served).take(&combined, &served);
    let changed = changed.expect("table mend + reading steps is taken in place");
    assert!(changed.remake, "past reading steps: must remake");
    assert_eq!(changed.repair.mended, 1, "short row padded by 1 cell");
    assert!(changed.repair.update.is_some(), "mend update emitted");
    let steps = changed.reading_steps;
    assert!(steps > READING_STEPS, "{steps} steps");
    let body = changed.doc.body().expect("valid mended body");
    let body = body.expect("non-empty mended body");
    let blocks = body.document()["content"].as_array().expect("content");
    let table = blocks.iter().find(|block| block["type"] == "table");
    let rows = &table.expect("table")["content"];
    assert_eq!(rows.as_array().expect("rows").len(), 3, "three rows");
    let cells = rows[2]["content"].as_array().expect("cells").len();
    assert_eq!(cells, 2, "third row padded to 2 cells");
    let remade = state_of(&from_body(&body));
    let steps = reading_steps(&remade, u64::MAX).expect("steps");
    assert_eq!(steps, 0, "remade takes 0 reading steps");
}

/// `from_state` opens canonical states (single-count fast path) and non-canonical states
/// cleanly, and refuses states past `READING_STEPS` before `yrs` reads them.
#[test]
fn from_state_opens_canonical_and_non_canonical_and_refuses_slow_states() {
    let canonical = state_of(&from_body(&body_of(&paragraphs(&["alpha", "beta"]))));
    let opened = from_state(&canonical, &ROOMY).expect("canonical state");
    assert_eq!(opened.state, canonical);
    assert_eq!(opened.state_bytes, canonical.len());
    assert_eq!(opened.changes, changes_of(&canonical));
    assert!(!opened.remake);

    // Non-canonical state: `state_of(&doc) != input`.
    let non_canonical = two_blocks_of_text();
    let opened = from_state(&non_canonical, &ROOMY).expect("non-canonical state settles");
    assert_ne!(opened.state, non_canonical, "squashed into canonical form");
    assert_eq!(json_of(opened.repair.body.as_ref()), paragraphs(&["abcd"]));
    let again = from_state(&opened.state, &ROOMY).expect("reopen");
    assert_eq!(again.state, opened.state);

    // State past `reading_steps` is refused before `yrs` reads it.
    let paragraph = || Content::element("paragraph");
    let first = vec![
        Change::under(Parent::body(), paragraph()),
        Change::after((1, 0), paragraph()),
    ];
    let second = vec![between(None, Some((1, 1)), paragraph())];
    let with_step = sent_by(vec![(1, first), (2, second)], Vec::new());
    let slow_limits = roomy_but(|it| it.reading_steps = Some(0));
    assert!(matches!(
        from_state(&with_step, &slow_limits),
        Err(TakeError::Update(UpdateError::TooManyReadingSteps { .. }))
    ));
}

/// Regression for in-place `Mend::Spans` when an untrusted update sets `colspan` or
/// `rowspan` on a table cell to a non-empty nested shared type (`YArray` / `YMap`):
/// deleting the attribute recursively deletes its descendants in `txn.delete_set()`, so
/// `remove_attr` must read the attribute's own `BranchID::Nested` ID before deletion
/// rather than picking a descendant ID as the replacement's left origin.
#[test]
fn mend_spans_replaces_non_empty_nested_shared_type_attr() {
    let base_doc = from_body(&body_of(&two_by_two_table_body()));
    // Peer sets `colspan` to a non-empty YArray and `rowspan` to a non-empty YMap on cell (0,0).
    let peer = copy_of(&base_doc).expect("copy");
    let before_sv = peer.transact().state_vector();
    {
        let root = peer.get_or_insert_xml_fragment(FIELD);
        let mut txn = peer.transact_mut();
        let Some(XmlOut::Element(table)) = root.get(&txn, 0) else {
            panic!("table");
        };
        let Some(XmlOut::Element(row)) = table.get(&txn, 0) else {
            panic!("row");
        };
        let Some(XmlOut::Element(cell)) = row.get(&txn, 0) else {
            panic!("cell");
        };
        cell.insert_attribute(&mut txn, "colspan", ArrayPrelim::from(["bad"]));
        cell.insert_attribute(&mut txn, "rowspan", MapPrelim::from([("k", "v")]));
    }
    let bad_spans = peer.transact().encode_diff_v1(&before_sv);

    let changed = Held::open(state_of(&base_doc), &ROOMY).take(&bad_spans, &ROOMY);
    let changed = changed.expect("nested shared-type spans mended cleanly in place");
    assert_eq!(changed.repair.mended, 1, "cell spans mended");
    let changed_state = changed.state.unwrap_or_else(|| changed.doc.state());
    let repair_update = changed.repair.update.expect("mend update emitted");
    let mended = changed.doc.body().expect("mended body");
    // The mended table has valid default spans (1x1).
    assert_eq!(json_of(mended.as_ref()), two_by_two_table_body());

    // Applying the emitted repair update to the peer converges to the exact same state and body.
    let decoded = yrs::Update::decode_v1(&repair_update).expect("valid repair update");
    peer.transact_mut().apply_update(decoded).expect("applies");
    let converged = to_body(&peer).expect("peer body");
    assert_eq!(json_of(converged.as_ref()), two_by_two_table_body());
    let same = same_state(&state_of(&peer), &changed_state);
    assert!(same, "peer and server states match");
}

/// A table mend that adds `writer_for` as a new client must still enforce `limits.clients`
/// and roll back byte-for-byte via `BodyDoc::rebuild` when exceeded.
#[test]
fn table_mend_refused_when_writer_exceeds_max_clients() {
    let base = state_of(&from_body(&body_of(&two_by_two_table_body())));
    let short_row = Editor::join(200, &base).add_table_row(1);
    let two_clients = roomy_but(|it| it.clients = Some(2));
    let refused = Held::open(base.clone(), &two_clients).take(&short_row, &two_clients);
    let err = refused.expect_err("3rd client from mend writer refused");
    let BodyTakeError::Dirty(TakeError::Update(UpdateError::TooManyClients { clients, limit })) =
        err
    else {
        panic!("expected Dirty(TooManyClients), got {err:?}");
    };
    assert_eq!((clients, limit), (3, 2));
    let rebuilt = BodyDoc::rebuild::<&[u8]>(&base, &[]).expect("rebuilt");
    assert_eq!(rebuilt.state(), base, "exact rollback");
}

/// Builds a valid base state with two paragraphs, two texts, and two distinct attributes
/// on paragraph 1 for misplaced-origin refusal tests:
/// - `(7, 0)` paragraph 1, `(7, 1)` `xml_text` 1, `(7, 2..8)` `"abcdef"`
/// - `(7, 8)` attr `k1="v1"` on P1
/// - `(7, 9)` paragraph 2, `(7, 10)` `xml_text` 2, `(7, 11..14)` `"xyz"`
/// - `(7, 14)` attr `k2="v2"` on P2, `(7, 15)` attr `k3="v3"` on P1
fn origin_test_base() -> Taken {
    let within = |clock| Parent::Change((7, clock));
    let attr = |clock, key, text| {
        Change::member(within(clock), key, Content::values(vec![value::text(text)]))
    };
    let base = vec![
        Change::under(Parent::body(), Content::element("paragraph")),
        Change::under(within(0), Content::xml_text()),
        Change::under(within(1), Content::text("abcdef")),
        attr(0, "k1", "v1"),
        Change::after((7, 0), Content::element("paragraph")),
        Change::under(within(9), Content::xml_text()),
        Change::under(within(10), Content::text("xyz")),
        attr(9, "k2", "v2"),
        attr(0, "k3", "v3"),
    ];
    from_state(&sent(7, base), &ROOMY).expect("valid base state")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RefusalStage {
    Any,
    PreApply,
}
use RefusalStage::{Any, PreApply};

fn assert_origin_refused(base: &Taken, label: &str, update: &[u8], stage: RefusalStage) {
    let copy_err = take_update(&base.doc, update, &ROOMY).expect_err(label);
    assert!(
        matches!(
            copy_err,
            TakeError::Update(
                UpdateError::Unreadable(_)
                    | UpdateError::LeavesUnreadable(_)
                    | UpdateError::Unappliable(_)
            )
        ),
        "{label}: unexpected error {copy_err:?}"
    );
    let held = BodyDoc::from_state(&base.state, &ROOMY).expect("open").doc;
    let in_place = held.take_in_place(Some(&base.state), base.changes, update, &ROOMY);
    let in_place = in_place.expect_err(label);
    assert!(
        stage == Any || matches!(in_place, BodyTakeError::Untouched { .. }),
        "{label}: expected Untouched pre-apply refusal, got {in_place:?}"
    );
}

/// Cross-parent, cross-member, 2-item `squash_left` panic bomb, non-type parent, and
/// mixed GC/live neighbour updates are cleanly refused without panicking.
#[test]
fn misplaced_origins_and_invalid_parents_are_refused() {
    let base = origin_test_base();
    let text_1 = Some((7, 2));
    // Left and right of two parents: text 1 and text 2.
    let cross_parent = between(text_1, Some((7, 11)), Content::text("q"));
    // A list item in text 1, and the attribute k1 on paragraph 1.
    let list_vs_attr = between(text_1, Some((7, 8)), Content::text("q"));
    // The attributes k1 and k3 of the same paragraph.
    let x = Content::values(vec![value::text("x")]);
    let diff_attrs = between(Some((7, 8)), Some((7, 15)), x);
    // A text item, (7, 2), used as parent.
    let non_type_parent = Change::under(Parent::Change((7, 2)), Content::text("a"));
    let after_gc = between(Some((19, 0)), text_1, Content::text("x"));
    for (label, client, changes) in [
        ("cross-parent", 10, vec![cross_parent]),
        ("list vs attr", 11, vec![list_vs_attr]),
        ("different attrs", 12, vec![diff_attrs]),
        ("non-type parent", 18, vec![non_type_parent]),
        // A collected (GC) neighbour paired with a live neighbour.
        ("mixed GC", 19, vec![Change::Collected(1), after_gc]),
    ] {
        assert_origin_refused(&base, label, &sent(client, changes), Any);
    }
}

/// All five untrusted update shapes that can reach `yrs`'s `ClientBlockList::squash_left`
/// map-lookup panic (client ID `< 7` so `item.right` stays `Some` and the list parent's
/// map never receives `k1`) are refused pre-apply (`Untouched`) with zero panics.
#[test]
fn squash_left_panic_bombs_are_refused_pre_apply() {
    let base = origin_test_base();
    let k1 = Some((7, 8));
    let in_text = |right, text| between(Some((7, 2)), right, Content::text(text));
    let next = |clock, right, text| between(Some((1, clock)), right, Content::text(text));
    let direct = vec![in_text(k1, "a"), next(0, k1, "b")];
    let zero_length = vec![in_text(k1, "a"), next(0, None, ""), next(0, k1, "b")];
    let propagated = vec![in_text(k1, "a"), next(0, None, "b"), next(1, None, "c")];
    let split = || (2, vec![in_text(k1, "ab")]);
    let across = vec![split(), (1, vec![in_text(Some((2, 1)), "x")])];
    let deleted = vec![(2, vec![(0, 1), (1, 1)])];
    for (label, update) in [
        ("direct two-item bomb", sent(1, direct)),
        ("zero-length item bypass", sent(1, zero_length)),
        ("right==None propagation", sent(1, propagated)),
        ("cross-client split-then-squash", sent_by(across, vec![])),
        (
            "delete-set split-then-squash",
            sent_by(vec![split()], deleted),
        ),
    ] {
        assert_origin_refused(&base, label, &update, PreApply);
    }
}

/// Identical `left == right`, self-origin/self-parent, inverted origins within one text
/// block or contiguous squashable chain, and cross-parent partial overlaps are refused.
#[test]
fn inverted_self_and_partial_overlap_origins_are_refused() {
    let base = origin_test_base();
    let x = || Content::text("x");
    let same = between(Some((7, 3)), Some((7, 3)), x());
    // `right_origin <= origin` inside one text block (double-split bug).
    let inverted = between(Some((7, 6)), Some((7, 3)), x());
    let self_left = Change::after((16, 1), Content::text("abc"));
    let self_parent = Change::under(Parent::Change((17, 0)), Content::text("a"));
    for (label, client, change, stage) in [
        ("identical left == right", 14, same, PreApply),
        ("inverted inside same text block", 15, inverted, Any),
        ("self left origin", 16, self_left, PreApply),
        ("self parent", 17, self_parent, PreApply),
    ] {
        assert_origin_refused(&base, label, &sent(client, vec![change]), stage);
    }
    // Partial overlap whose original parent disagrees with `(7, 15)` (attr k3 on P1).
    let overlap = Change::under(Parent::body(), Content::Deleted(2));
    let overlap = Update::of(7, 15, vec![overlap]).bytes();
    assert_origin_refused(&base, "cross-parent partial overlap", &overlap, PreApply);

    // Inverted origins across a contiguous squashable chain `(8, 0..2)` + `(8, 2..4)`.
    let chain = vec![
        Change::after((7, 7), Content::text("gh")),
        Change::after((8, 1), Content::text("ij")),
    ];
    let chained = take_update(&base.doc, &sent(8, chain), &ROOMY);
    let chained = chained.expect("valid contiguous text chain");
    let inverted_chain = sent(20, vec![between(Some((8, 3)), Some((8, 1)), x())]);
    assert!(
        take_update(&chained.doc, &inverted_chain, &ROOMY).is_err(),
        "inverted origins across squashable chain must be refused"
    );
}

/// `BodyDoc::settle` settles canonical and non-canonical states cleanly, and returns the
/// original intact `BodyDoc` inside `SettleError::doc` on failure so callers never lose
/// edits.
#[test]
fn body_doc_settle_verifies_canonical_and_non_canonical_and_preserves_doc_on_error() {
    let empty = || Held {
        doc: BodyDoc::new(),
        state: state_of(&new_doc()),
    };
    // 1. Non-canonical update (two adjacent text changes of client 7) taken in place is
    //    not squashed until `settle` runs; `settle` converges to canonical form.
    let changed = empty().take(&two_blocks_of_text(), &ROOMY).expect("taken");
    let state = changed.state.unwrap_or_else(|| changed.doc.state());
    let settled = changed.doc.settle(state, &ROOMY);
    let settled = settled.expect("non-canonical settles cleanly");
    let body = settled.doc.body().expect("body");
    assert_eq!(json_of(body.as_ref()), paragraphs(&["abcd"]));
    // Settling an already-canonical doc succeeds in 1 pass with matching state.
    let canonical = settled.state.clone();
    let again = settled.doc.settle(settled.state, &ROOMY);
    let again = again.expect("canonical settles");
    assert!(same_state(&again.state, &canonical));

    // 2. When settling fails (`reading_steps: Some(0)` on a 1-step doc, or tight
    //    `state_bytes`), `SettleError::doc` returns the live doc completely intact.
    let paragraph = || Content::element("paragraph");
    let first = vec![
        Change::under(Parent::body(), paragraph()),
        Change::under(Parent::Change((1, 0)), Content::xml_text()),
        Change::under(Parent::Change((1, 1)), Content::text("keep-me")),
        Change::after((1, 0), paragraph()),
    ];
    let second = vec![between(None, Some((1, 9)), paragraph())];
    let with_step = sent_by(vec![(1, first), (2, second)], Vec::new());
    let taken = empty().take(&with_step, &ROOMY);
    let taken = taken.expect("taken under roomy limits");
    let state = taken.state.unwrap_or_else(|| taken.doc.state());
    let expected_body = taken.doc.body().expect("body");
    let zero_steps = roomy_but(|it| it.reading_steps = Some(0));
    let err = taken.doc.settle(state.clone(), &zero_steps);
    let err = err.expect_err("zero reading steps fails settle");
    assert!(matches!(err.error, UpdateError::TooManyReadingSteps { .. }));
    assert_eq!(err.doc.body().expect("intact body"), expected_body);
    let tight_bytes = roomy_but(|it| it.state_bytes = 1);
    let err = err.doc.settle(state, &tight_bytes);
    let err = err.expect_err("tight state_bytes fails settle");
    assert!(matches!(err.error, UpdateError::DocumentTooLarge { .. }));
    assert_eq!(err.doc.body().expect("intact body"), expected_body);
}

/// A board view of the `n`th view.
fn board_view(n: usize) -> Value {
    json!({"type": "boardView", "attrs": {"viewId": format!("01930000-0000-7000-8000-{:012x}", 0xc001 + n)}})
}

/// Where a board view is appended: at the root, or in the toggle that is its first child.
#[derive(Debug, Clone, Copy)]
enum Within {
    Root,
    Toggle,
}

/// The update of a board view of the `n`th view appended `within`.
fn board_view_added(doc: &Doc, n: usize, within: Within) -> Vec<u8> {
    let view_id = format!("01930000-0000-7000-8000-{:012x}", 0xc001 + n);
    edit(doc, |txn, root| {
        let view = match within {
            Within::Root => root.push_back(txn, XmlElementPrelim::empty("boardView")),
            Within::Toggle => {
                let Some(XmlOut::Element(toggle)) = root.get(txn, 0) else {
                    panic!("a toggle first");
                };
                let Some(XmlOut::Element(content)) = toggle.get(txn, 1) else {
                    panic!("what the toggle hides");
                };
                content.push_back(txn, XmlElementPrelim::empty("boardView"))
            }
        };
        view.insert_attribute(txn, "viewId", view_id);
    })
}

/// A body shows at most ten board views, counted over the whole document: the tenth is
/// taken, in the document or in a toggle, and counted; an eleventh is refused, not
/// repaired, whether the document is taken whole or in place.
#[test]
fn an_eleventh_board_view_is_refused() {
    let mut blocks = vec![json!({"type": "details", "content": [
        {"type": "detailsSummary", "content": [{"type": "text", "text": "views"}]},
        {"type": "detailsContent", "content": [board_view(0)]},
    ]})];
    blocks.extend((1..9).map(board_view));
    let body = body_of(&json!({"type": "doc", "content": blocks}));
    assert_eq!(body.board_view_count(), 9);
    let doc = from_body(&body);
    for within in [Within::Root, Within::Toggle] {
        let tenth = board_view_added(&doc, 9, within);
        let taken = take_update(&doc, &tenth, &ROOMY).expect("the tenth is taken");
        let body = taken.repair.body.clone().expect("a body");
        assert_eq!(body.board_view_count(), 10, "{within:?}");
        assert_eq!(BodyDoc::from_body(Some(&body)).board_views(), 10);
        let eleventh = board_view_added(&taken.doc, 10, within);
        assert_eq!(
            take_update(&taken.doc, &eleventh, &ROOMY).map(|_| ()),
            Err(TakeError::Body(BodyError::TooManyBoardViews)),
            "{within:?}"
        );
        let state = state_of(&taken.doc);
        let opened = BodyDoc::from_state(&state, &ROOMY).expect("opened").doc;
        assert_eq!(opened.board_views(), 10);
        let Err(BodyTakeError::Untouched { error: refused, .. } | BodyTakeError::Dirty(refused)) =
            opened.take_in_place(None, changes_of(&state), &eleventh, &ROOMY)
        else {
            panic!("an eleventh board view is taken in place");
        };
        let too_many = TakeError::Body(BodyError::TooManyBoardViews);
        assert_eq!(refused, too_many, "{within:?}");
    }
}
