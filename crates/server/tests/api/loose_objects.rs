//! The objects of the file storage whose record went: removed by the housekeeping,
//! tried again when the removal fails, and finished when a run was cut off. And what
//! keeps an object: a record of any board or organization.

use fvoci_model::{
    BlobKey, ContainerVisibility, FileRecord, OrgKind, Upload, UploadPurpose, UserWorkspace,
    Workspace, new_id,
};
use fvoci_server::app::{
    RemovedObjects, UNRECORDED_MIN_AGE_MILLIS, Unrecorded, WRITING_GRACE_MILLIS,
};
use fvoci_server::auth::now_millis;
use fvoci_server::auth::secret::new_secret;
use fvoci_server::storage::FaultyOp;
use fvoci_store::{LooseState, Store};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;

use crate::common::TEST_WS;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::files::{key_of, upload, uploaded_id};
use crate::metrics::{sample, scrape};
use crate::uploads::s3_server;

const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// Lists every stored object path currently in `ts`'s backend, sorted.
async fn stored_paths(ts: &TestServer) -> Vec<String> {
    use futures_util::TryStreamExt as _;

    let listed = ts.app.files().list().try_collect::<Vec<_>>().await;
    let listed = listed.expect("the storage is listed");
    let mut paths: Vec<String> = listed.into_iter().map(|object| object.path).collect();
    paths.sort();
    paths
}

/// An open board of the test workspace.
async fn open_board(ts: &TestServer) -> fvoci_model::Container {
    let open = ContainerVisibility::Open;
    ts.create_board(TEST_WORKSPACE_ID, open).await
}

/// What a run of the housekeeping removed, failed to remove and kept.
const fn tally(removed: usize, failed: usize, kept: usize) -> RemovedObjects {
    RemovedObjects {
        removed,
        failed,
        kept,
    }
}

/// Makes the storage fail its next `times` calls of `op`.
fn fail(ts: &TestServer, op: FaultyOp, times: u32) {
    let faults = ts.app.files().faults();
    let faults = faults.expect("a test's storage takes faults");
    faults.fail(op, times);
}

/// Purges the whole trash, through the housekeeping's handle.
async fn purge(ts: &TestServer, what: &str) {
    let housekeeping = ts.app.housekeeping();
    let purged = housekeeping.store().purge_trash(i64::MAX).await;
    purged.expect(what);
}

/// Collects every file no block shows, through the housekeeping's handle, and counts them.
async fn collect_unshown(ts: &TestServer, what: &str) -> usize {
    let housekeeping = ts.app.housekeeping();
    let collected = housekeeping.store().collect_unreferenced_files(i64::MAX);
    collected.await.expect(what).len()
}

/// The record of a file of `board_id` stored at `path`.
fn record_of(board_id: &str, name: &str, path: &str, size: i64, created_at: i64) -> FileRecord {
    FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: name.to_owned(),
        path: path.to_owned(),
        size,
        created_at,
        ..FileRecord::default()
    }
}

/// Uploads a file to a new board and returns the board, its stored name, and storage path.
async fn uploaded_file(ts: &TestServer, data: &[u8]) -> (String, String, String) {
    let board = open_board(ts).await;
    let response = upload(&ts.client, &board.id, "a.txt", data).await;
    response.check_created();
    let stored_name = uploaded_id(&response);
    let info = ts.app.store().get_file_record(&board.id, &stored_name);
    let info = info.await.expect("the file is recorded");
    (board.id, stored_name, info.path)
}

/// Uploads a file to a new board and returns the board and the file's place in the
/// file storage.
pub(crate) async fn uploaded(ts: &TestServer, data: &[u8]) -> (String, String) {
    let (board_id, _, path) = uploaded_file(ts, data).await;
    (board_id, path)
}

pub(crate) async fn exists(ts: &TestServer, path: &str) -> bool {
    let found = ts.app.files().exists(path).await;
    found.expect("the storage is read")
}

pub(crate) async fn remove_doomed(ts: &TestServer, now: i64) -> RemovedObjects {
    let removed = ts.app.housekeeping().remove_doomed_objects(now).await;
    removed.expect("the doomed objects are read")
}

/// The objects of the records that the collection of unshown files and the purge of the
/// trash remove are removed by the housekeeping; one whose removal fails stays listed,
/// with the failure noted, until it is due again and goes.
async fn doomed_objects_are_removed_and_tried_again(ts: &TestServer) {
    let (_, unshown) = uploaded(ts, b"shown by no block").await;
    let (board_id, purged) = uploaded(ts, b"of a purged board").await;
    let trashed = format!("{TEST_WS}/containers/{board_id}");
    ts.client.delete(&trashed).await.check_no_content();
    purge(ts, "the trash is purged").await;
    collect_unshown(ts, "the files no block shows are collected").await;
    assert!(
        exists(ts, &unshown).await && exists(ts, &purged).await,
        "the objects stay until the housekeeping removes them"
    );

    fail(ts, FaultyOp::Delete, 1);
    let now = now_millis();
    let first = remove_doomed(ts, now).await;
    assert_eq!(first, tally(1, 1, 0), "one removal fails");
    let listed = all_listed(ts).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    let failed = &listed[0];
    assert!(exists(ts, &failed.path).await, "its object is there");
    let noted = (failed.state, failed.attempts, failed.last_error.as_str());
    assert_eq!(noted, (LooseState::Doomed, 1, "io"), "the failure is noted");
    assert!(failed.retry_at > now, "tried again later: {failed:?}");

    let early = remove_doomed(ts, now).await;
    assert_eq!(early, RemovedObjects::default(), "not before it is due");
    let due = remove_doomed(ts, now + DAY_MILLIS).await;
    assert_eq!(due, tally(1, 0, 0), "and then it goes");
    assert!(
        !exists(ts, &unshown).await && !exists(ts, &purged).await,
        "both objects are gone"
    );
    assert_eq!(all_listed(ts).await, [], "nothing is left listed");
}

/// A run cut off between the removal of an object and taking it off the list leaves it
/// listed; the next run finds it gone and takes it off.
async fn a_run_cut_off_after_the_removal_is_finished_by_the_next(ts: &TestServer) {
    let (_, path) = uploaded(ts, b"removed, still listed").await;
    collect_unshown(ts, "collected").await;
    let cut_off = ts.app.files().delete(&path).await;
    cut_off.expect("the removal of the run that was cut off");
    let found = remove_doomed(ts, now_millis()).await;
    assert_eq!(found, tally(1, 0, 0), "the object is found gone");
    assert_eq!(all_listed(ts).await, [], "and taken off the list");
}

#[tokio::test]
async fn doomed_objects_on_the_disk_are_removed_and_tried_again() {
    let ts = Setup::native().start().await.init_basic().await;
    doomed_objects_are_removed_and_tried_again(&ts).await;
    a_run_cut_off_after_the_removal_is_finished_by_the_next(&ts).await;
    ts.teardown().await;
}

#[tokio::test]
#[ignore = "needs an S3-compatible server; see tests/storage.rs"]
async fn with_s3_doomed_objects_are_removed_and_tried_again() {
    let ts = s3_server().await;
    doomed_objects_are_removed_and_tried_again(&ts).await;
    a_run_cut_off_after_the_removal_is_finished_by_the_next(&ts).await;
    ts.teardown().await;
}

/// Writes a file of `board_id` and records it through `owner`, and returns its place.
async fn recorded_file(ts: &TestServer, owner: &Store, board_id: &str) -> String {
    let secret = new_secret();
    let stored_name = format!("{secret}.txt");
    let path = key_of(ts, board_id, &secret).await;
    let written = ts.app.files().write(&path, &mut &b"recorded"[..]).await;
    written.expect("the file is written");
    let record = record_of(board_id, &stored_name, &path, 8, 1);
    let recorded = owner.save_file_record(&record).await;
    recorded.expect("the file is recorded");
    path
}

/// An upload session of the second user, on a board of the test's organization, that
/// makes its file at `path`: as only a wrong call of the store could store one.
async fn misbound_upload(ts: &TestServer, path: &str) -> Upload {
    let board = open_board(ts).await;
    let upload = Upload {
        id: new_id(),
        user_id: ts.client2.me().await.id,
        purpose: UploadPurpose::File,
        container_id: board.id,
        name: "misbound.txt".to_owned(),
        size: 8,
        created_at: now_millis(),
        expires_at: now_millis() + 60_000,
        multipart_id: "left-over-multipart".to_owned(),
        path: path.to_owned(),
        ..Upload::default()
    };
    let stored = ts.app.store().create_tus_upload(&upload, None).await;
    stored.expect("the session is stored");
    upload
}

/// Abandons a session that makes its file at the place of a recorded file of another
/// board, and checks that the file is still there.
async fn abandoning_it_keeps_the_file(ts: &TestServer, path: &str) {
    let upload = misbound_upload(ts, path).await;
    let ended = format!("{TEST_WS}/uploads/{}", upload.id);
    let ended = ts.client2.request(reqwest::Method::DELETE, &ended);
    let ended = Client::send(ended.header("Tus-Resumable", "1.0.0")).await;
    ended.check_no_content();
    assert!(
        exists(ts, path).await,
        "the recorded file is still there after the session that named its place went"
    );
}

/// A session that names the place of another board's recorded file does not take the
/// file with it when it is abandoned: whether an object may go is asked of every
/// record, whatever board the session names.
#[tokio::test]
async fn abandoning_a_misbound_upload_keeps_another_boards_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let path = recorded_file(&ts, ts.app.store(), &board.id).await;
    abandoning_it_keeps_the_file(&ts, &path).await;
    ts.teardown().await;
}

/// The same across organizations: a session of one organization that names the place
/// of another organization's file does not take it with it (an object's place is one
/// across organizations).
#[tokio::test]
async fn abandoning_a_misbound_upload_keeps_another_organizations_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let (theirs, board_id) = another_organizations_board(&ts).await;
    let path = recorded_file(&ts, &theirs, &board_id).await;
    abandoning_it_keeps_the_file(&ts, &path).await;
    ts.teardown().await;
}

/// A second organization, a board of it, and the handle that reaches its rows.
async fn another_organizations_board(ts: &TestServer) -> (Store, String) {
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let org_id = ts.app.store().create_organization("another", &workspace);
    let org_id = org_id.await.expect("a second organization is made");
    let theirs = ts.app.store().for_org(&org_id).expect("an identifier");
    let mut board = fvoci_model::Container {
        id: new_id(),
        workspace_id: workspace.id.clone(),
        visibility: ContainerVisibility::Open,
        ..fvoci_model::Container::default()
    };
    let me = ts.client.me().await.id;
    let stored = theirs.insert_container(&mut board, &me).await;
    stored.expect("their board is stored");
    (theirs, board.id)
}

/// The test's organization dooms the place of a recorded file, as a wrong call of the
/// store could (a mark of writing at the place, gone stale): the housekeeping asks of
/// every organization before it removes anything, keeps the file, takes the row off the
/// list and counts it as an error.
async fn a_doomed_object_that_is_held_is_kept(ts: &TestServer, path: &str) {
    let marked = ts.app.store().mark_writing(path, 0).await;
    marked.expect("the place is marked");
    let (kept, held) = (remove_doomed(ts, now_millis()).await, tally(0, 0, 1));
    assert_eq!(kept, held, "the held object is kept, as an error");
    assert!(exists(ts, path).await, "the recorded file is still there");
    assert_eq!(all_listed(ts).await, [], "and taken off the list");
}

#[tokio::test]
async fn a_doomed_object_that_another_board_holds_is_kept() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let path = recorded_file(&ts, ts.app.store(), &board.id).await;
    a_doomed_object_that_is_held_is_kept(&ts, &path).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_doomed_object_that_another_organization_holds_is_kept() {
    let ts = Setup::native().start().await.init_basic().await;
    let (theirs, board_id) = another_organizations_board(&ts).await;
    let path = recorded_file(&ts, &theirs, &board_id).await;
    a_doomed_object_that_is_held_is_kept(&ts, &path).await;
    ts.teardown().await;
}

/// A file whose record cannot be written, as its board went to the trash while it was
/// sent, leaves no object and nothing listed. One the storage fails to write is doomed
/// and removed by the housekeeping once what the storage may have taken is there.
async fn a_file_that_is_not_recorded_leaves_nothing(ts: &TestServer) {
    let before_paths = stored_paths(ts).await;
    let board = open_board(ts).await;
    let (mut writer, mut reader) = tokio::io::duplex(64);
    let app = ts.app.clone();
    let board_id = board.id.clone();
    let write =
        tokio::spawn(async move { app.save_file(&mut reader, &board_id, "slow.txt").await });
    let begun = writer.write_all(b"the first bytes").await;
    begun.expect("the write takes them");
    let trashed = format!("{TEST_WS}/containers/{}", board.id);
    ts.client.delete(&trashed).await.check_no_content();
    let refused = finish(writer, write).await;
    refused.expect_err("the record of a board that went fails");
    let after = stored_paths(ts).await;
    assert_eq!(after, before_paths, "the object went with the failure");
    assert_eq!(all_listed(ts).await, [], "and nothing is left listed");

    let (board, app) = (open_board(ts).await, &ts.app);
    fail(ts, FaultyOp::Write, 1);
    let mut never = &b"never written"[..];
    let unwritten = app.save_file(&mut never, &board.id, "a.txt").await;
    unwritten.expect_err("the storage fails");
    let listed = all_listed(ts).await;
    assert_eq!(listed.len(), 1, "the place is doomed: {listed:?}");
    let now = now_millis();
    let settled = now + 2 * 60 * 60 * 1000;
    assert_eq!(
        remove_doomed(ts, settled).await,
        tally(1, 0, 0),
        "and removed by the housekeeping, with nothing there"
    );

    // The storage took the object and its answer was lost: the object is left until
    // the housekeeping removes it, by when a late write is there.
    fail(ts, FaultyOp::WriteAnswerLost, 1);
    let mut taken = &b"taken, answer lost"[..];
    let lost = app.save_file(&mut taken, &board.id, "b.txt").await;
    lost.expect_err("the storage answers a failure");
    let listed = all_listed(ts).await;
    let [doomed] = listed.as_slice() else {
        panic!("one place is doomed: {listed:?}");
    };
    assert_eq!(doomed.state, LooseState::Doomed, "{doomed:?}");
    assert!(doomed.retry_at > now, "not removed at once: {doomed:?}");
    assert!(exists(ts, &doomed.path).await, "the object is there");
    let (early, none) = (remove_doomed(ts, now).await, RemovedObjects::default());
    assert_eq!(early, none, "not before the write has settled");
    let late = remove_doomed(ts, settled).await;
    assert_eq!(late, tally(1, 0, 0), "then it goes");
    assert!(!exists(ts, &doomed.path).await, "the object is gone");
}

/// Every listed object, of every organization.
pub(crate) async fn all_listed(ts: &TestServer) -> Vec<fvoci_store::LooseObject> {
    let listed = ts.app.housekeeping().store().loose_objects().await;
    listed.expect("listed")
}

/// A slow `StreamingBlobSink` write completes cleanly and leaves no mark; a marked write
/// (`mark_writing` -> `record_written_file`) is left alone within its grace, doomed past
/// its grace, and an unmarked orphan blob left by a crash is swept by reconciliation.
async fn the_housekeeping_leaves_a_slow_write_alone(ts: &TestServer) {
    let (board, store, files) = (open_board(ts).await, ts.app.store(), ts.app.files());
    let secret = new_secret();
    let stored_name = format!("{secret}.txt");
    let path = key_of(ts, &board.id, &secret).await;
    let now = now_millis();
    let grace = now + WRITING_GRACE_MILLIS;
    store.mark_writing(&path, grace).await.expect("marked");
    let written = files.write(&path, &mut &b"marked within grace"[..]).await;
    written.expect("written");
    let within = remove_doomed(ts, grace - 60_000).await;
    let none = RemovedObjects::default();
    assert_eq!(within, none, "nothing is doomed within the grace");
    let record = record_of(&board.id, &stored_name, &path, 19, now);
    let recorded = store.record_written_file(&record).await.expect("recorded");
    assert!(recorded, "within grace the mark was still live");
    assert!(exists(ts, &path).await, "the object is there");
    assert_eq!(all_listed(ts).await, [], "the record took the mark away");

    let stale_secret = new_secret();
    let stale_name = format!("{stale_secret}.txt");
    let stale_path = key_of(ts, &board.id, &stale_secret).await;
    let marked = store.mark_writing(&stale_path, grace).await;
    marked.expect("marked stale");
    let written = files.write(&stale_path, &mut &b"outlasted grace"[..]).await;
    written.expect("written stale");
    let past_the_grace = grace + 60_000;
    remove_doomed(ts, past_the_grace).await;
    let record = record_of(&board.id, &stale_name, &stale_path, 15, now);
    let late = store.record_written_file(&record).await;
    let late = late.expect("late call runs");
    assert!(!late, "a write doomed while it went on is not recorded");
    let listed = all_listed(ts).await;
    assert_eq!(
        paths_of(&listed, LooseState::Doomed),
        [stale_path.as_str()],
        "what it wrote is doomed again"
    );
    let removed = remove_doomed(ts, past_the_grace).await;
    assert_eq!(removed, tally(1, 0, 0), "and removed");
    assert!(!exists(ts, &stale_path).await, "the object is gone");
    let record = store.get_file_record(&board.id, &stale_name).await;
    assert!(record.is_err(), "nothing is recorded");
    an_unmarked_orphan_blob_is_reconciled_and_removed(ts).await;
}

/// Crash/orphan proof: an unmarked `blobs/{uuid}` object left in storage without any
/// DB record or loose mark cannot outlive reconciliation + doomed cleanup.
async fn an_unmarked_orphan_blob_is_reconciled_and_removed(ts: &TestServer) {
    let orphan_blob = BlobKey::for_id(&new_id());
    let crashed = bytes::Bytes::from_static(b"crashed orphan");
    let put = ts.app.files().put_bytes(&orphan_blob, crashed).await;
    put.expect("orphan blob written");
    let there = exists(ts, &orphan_blob).await;
    assert!(there, "orphan blob exists before reconcile");
    let future = now_millis() + UNRECORDED_MIN_AGE_MILLIS + 60_000;
    let housekeeping = ts.app.housekeeping();
    let reconciled = housekeeping.reconcile_files(Unrecorded::Doom, future);
    let reconciled = reconciled.await.expect("reconcile");
    assert_eq!(reconciled.doomed, 1, "orphan blob doomed: {reconciled:?}");
    let removed = remove_doomed(ts, future).await;
    assert_eq!(removed, tally(1, 0, 0), "orphan blob removed");
    assert!(!exists(ts, &orphan_blob).await, "orphan blob is gone");
}

fn paths_of(objects: &[fvoci_store::LooseObject], state: LooseState) -> Vec<&str> {
    let of_state = objects.iter().filter(|object| object.state == state);
    of_state.map(|object| object.path.as_str()).collect()
}

/// Ends a slow write and returns what it answered.
async fn finish(
    mut writer: tokio::io::DuplexStream,
    write: tokio::task::JoinHandle<Result<String, fvoci_server::error::AppError>>,
) -> Result<String, fvoci_server::error::AppError> {
    let ended = writer.write_all(b" and the last").await;
    ended.expect("the write takes them");
    drop(writer);
    write.await.expect("the write does not panic")
}

#[tokio::test]
async fn on_the_disk_a_write_is_marked_until_it_is_recorded() {
    let ts = Setup::native().start().await.init_basic().await;
    a_file_that_is_not_recorded_leaves_nothing(&ts).await;
    the_housekeeping_leaves_a_slow_write_alone(&ts).await;
    // Crash proof for unmarked local spill files: `sweep_temporary_files` clears them.
    let spill_dir = ts.app.config().tmp_dir().join("blob-streams");
    let made = tokio::fs::create_dir_all(&spill_dir).await;
    made.expect("spill dir");
    let spill_file = spill_dir.join(format!("{}.part", new_id()));
    let spilled = tokio::fs::write(&spill_file, b"crashed spill").await;
    spilled.expect("spill written");
    let removed = ts.app.housekeeping().sweep_temporary_files().await;
    let removed = removed.expect("sweep");
    assert!(removed >= 1, "crashed spill file removed: {removed}");
    assert!(!spill_file.exists(), "spill file gone after restart sweep");
    ts.teardown().await;
}

#[tokio::test]
#[ignore = "needs an S3-compatible server; see tests/storage.rs"]
async fn with_s3_a_write_is_marked_until_it_is_recorded() {
    let ts = s3_server().await;
    a_file_that_is_not_recorded_leaves_nothing(&ts).await;
    the_housekeeping_leaves_a_slow_write_alone(&ts).await;
    ts.teardown().await;
}

/// A blob-backed file copied with a card shares its blob ref cleanly without copying the
/// object; a non-blob file copied with a card is marked while copied, and a copy the
/// storage fails is doomed and removed once settled, leaving the attachment out.
#[tokio::test]
async fn a_copied_file_is_marked_until_it_is_recorded() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board_id, stored_name, blob_path) = uploaded_file(&ts, b"copied with its card").await;
    let store = ts.app.store();
    let orig = store.get_file_record(&board_id, &stored_name).await;
    let blob_id = orig.expect("orig").blob_id.expect("blob-backed upload");
    let attachment = |file_id: &str| fvoci_model::Block {
        id: new_id(),
        container_id: board_id.clone(),
        block_type: fvoci_model::BlockType::Attachment,
        fields: serde_json::from_value(json!({ "fileId": file_id })).expect("an object"),
        ..fvoci_model::Block::default()
    };

    let mut copied = vec![attachment(&stored_name)];
    ts.app.copy_card_files_into(&board_id, &mut copied).await;
    let copy = copied[0].fields["fileId"].as_str();
    let copy = copy.expect("a file name").to_owned();
    assert!(!copy.is_empty() && copy != stored_name, "a copy: {copy:?}");
    let record = store.get_file_record(&board_id, &copy).await;
    let record = record.expect("the copy is recorded");
    assert_eq!(record.path, blob_path, "same-org blob copy shares path");
    let refs = store.blob_ref_count(&blob_id).await.expect("refs");
    assert_eq!(refs, Some(2), "blob ref_count incremented");
    assert!(exists(&ts, &record.path).await, "and there");
    assert_eq!(all_listed(&ts).await, [], "no loose mark left");

    // Non-blob legacy file copy goes through MarkedPlace::copy_from + FaultyOp::Copy.
    let legacy_path = recorded_file(&ts, store, &board_id).await;
    let legacy_name = format!("{}.txt", legacy_path.rsplit('/').next().unwrap_or_default());
    fail(&ts, FaultyOp::Copy, 1);
    let mut failed = vec![attachment(&legacy_name)];
    ts.app.copy_card_files_into(&board_id, &mut failed).await;
    assert_eq!(failed, [], "the attachment of no copy is left out");
    let listed = all_listed(&ts).await;
    let doomed = paths_of(&listed, LooseState::Doomed).len();
    assert_eq!(doomed, 1, "a copy that failed is doomed: {listed:?}");
    let removed = remove_doomed(&ts, now_millis() + 2 * 60 * 60 * 1000).await;
    assert_eq!(removed, tally(1, 0, 0), "and removed once it has settled");
    assert_eq!(all_listed(&ts).await, [], "nothing is left listed");
    ts.teardown().await;
}

/// The metrics count the listed objects by state, and the doomed ones whose removal
/// failed again when it was tried again by the kind of the error, after each run of the
/// housekeeping.
#[tokio::test]
async fn the_metrics_count_the_list_and_the_failing_removals() {
    let setup = Setup::native().metrics_at("127.0.0.1:0");
    let ts = setup.start().await.init_basic().await;
    uploaded(&ts, b"its removal fails").await;
    collect_unshown(&ts, "collected").await;
    fail(&ts, FaultyOp::Delete, 2);
    let now = now_millis();
    remove_doomed(&ts, now).await;
    let (doomed, failing) = ([("state", "doomed")], [("error", "io")]);
    let counted = |body: &str| {
        let failing = sample(body, "fvoci_loose_object_removals_failing", &failing);
        (sample(body, "fvoci_loose_objects", &doomed), failing)
    };
    let body = scrape(&ts).await;
    assert_eq!(
        counted(&body),
        (Some(1.0), Some(0.0)),
        "failed once, not yet tried again: {body}"
    );
    remove_doomed(&ts, now + 90 * 60 * 1000).await;
    let body = scrape(&ts).await;
    assert_eq!(
        counted(&body),
        (Some(1.0), Some(1.0)),
        "failed again when tried again: {body}"
    );
    remove_doomed(&ts, now + DAY_MILLIS).await;
    let body = scrape(&ts).await;
    assert_eq!(counted(&body), (Some(0.0), Some(0.0)), "{body}");
    ts.teardown().await;
}

/// A cross-organization `copy-to-workspace` copies its files before it makes anything;
/// one that fails at its second file makes nothing and leaves none of what it wrote: the
/// first copy is removed at once, and the mark of the one that failed goes with the
/// doomed objects. Same-organization `copy-to-workspace` succeeds without lock inversion.
#[tokio::test]
async fn a_copy_to_a_workspace_that_fails_at_a_file_leaves_none_of_its_files() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces.iter().find(|w| w.kind == OrgKind::Personal);
    let personal_ws = personal_ws.expect("personal workspace").id.clone();
    let private = ContainerVisibility::Private;
    let board = ts.create_board(TEST_WORKSPACE_ID, private).await;
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
    let card = json!({"title": "with files"});
    let card: Value = ts.client.post(&cards, &card).await.created_json();
    let card_id = card["id"].as_str().expect("a card");
    let attachments = format!("{cards}/{card_id}/attachments");
    for (name, data) in [("one.txt", b"the first"), ("two.txt", b"the other")] {
        let file_id = uploaded_id(&upload(&ts.client, &board.id, name, data).await);
        let file = json!({"fileId": file_id});
        ts.client.post(&attachments, &file).await.check_created();
    }
    // Same-org copy with multiple blob-backed files succeeds cleanly (no Blob rank inversion).
    let copy = format!("{TEST_WS}/containers/{}/copy-to-workspace", board.id);
    let same = json!({"targetWorkspaceId": TEST_WORKSPACE_ID});
    ts.client.post(&copy, &same).await.check_created();

    let personal_boards = async || {
        let boards = ts.client.get(&format!("/w/{personal_ws}/boards")).await;
        boards.ok_json::<Vec<Value>>().len()
    };
    let (boards_before, stored_before) = (personal_boards().await, stored_paths(&ts).await);
    assert_eq!(stored_before.len(), 2, "{stored_before:?}");
    assert_eq!(all_listed(&ts).await, [], "nothing is listed before");

    let faults = ts.app.files().faults();
    let faults = faults.expect("a test's storage takes faults");
    faults.fail_after(FaultyOp::Copy, 1, 1);
    let other = json!({"targetWorkspaceId": personal_ws});
    let failed = ts.client.post(&copy, &other).await;
    failed.check_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(personal_boards().await, boards_before, "no copy is made");
    let stored = stored_paths(&ts).await;
    assert_eq!(stored, stored_before, "the first copy is removed at once");
    let listed = all_listed(&ts).await;
    let doomed = paths_of(&listed, LooseState::Doomed).len();
    assert_eq!(
        doomed, 1,
        "the mark of the copy that failed is doomed: {listed:?}"
    );
    remove_doomed(&ts, now_millis() + 2 * 60 * 60 * 1000).await;
    assert_eq!(all_listed(&ts).await, [], "nothing is left listed");
    assert_eq!(stored_paths(&ts).await, stored_before, "nor stored");
    ts.teardown().await;
}

/// Purging a board or collecting unreferenced files that contain both an older
/// unversioned blob-backed file and a newer versioned file (whose version `blob_id`
/// sorts after the older file's `blob_id`) acquires `LockRank::Blob` in one sorted pass.
#[tokio::test]
async fn purge_board_with_versioned_and_older_unversioned_file() {
    let ts = Setup::native().start().await.init_basic().await;
    for mode in ["purge", "collect"] {
        let board = open_board(&ts).await;
        let (client, id) = (&ts.client, board.id.as_str());
        // Oldest blob: an unversioned file.
        let plain = upload(client, id, "plain.txt", format!("{mode}-plain").as_bytes()).await;
        plain.check_created();
        // Newer file with an even newer version (v2 blob_id > plain blob_id).
        let v1 = upload(client, id, "v.txt", format!("{mode}-v1").as_bytes()).await;
        v1.check_created();
        let file_id = uploaded_id(&v1);
        let v2 = upload(client, id, "next.txt", format!("{mode}-v2").as_bytes()).await;
        v2.check_created();
        let next_id = uploaded_id(&v2);
        let versions = format!("{TEST_WS}/containers/{id}/files/{file_id}/versions");
        let version = json!({"baseVersion": 1, "fileId": next_id});
        client.post(&versions, &version).await.check_created();

        if mode == "purge" {
            let trashed = client.delete(&format!("{TEST_WS}/containers/{id}")).await;
            trashed.check_no_content();
            purge(&ts, "purge trash without Blob lock inversion").await;
        } else {
            let what = "collect unreferenced without Blob lock inversion";
            assert_eq!(collect_unshown(&ts, what).await, 2, "both files collected");
        }
    }
    ts.teardown().await;
}
