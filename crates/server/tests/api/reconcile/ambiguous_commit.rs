//! A `COMMIT` whose outcome the server cannot know (`StoreError::CommitOutcomeUnknown`):
//! what the transaction would have held is never released at once. Each caller that
//! staged objects is run with the answer of its `COMMIT` lost (the rows are there) and,
//! where its objects are marked, with the `COMMIT` itself lost (the rows are not): the
//! sweep keeps what a row holds and removes the rest, both only after the settle window.
//! A run that cannot give back what an import left listed is a failed one.

use fvoci_model::{BlobKey, Block, BlockType, ContainerVisibility, JsonMap, new_id};
use fvoci_server::app::{ImportFormat, NoteGrouping, NoteImport, WRITING_GRACE_MILLIS};
use fvoci_server::auth::now_millis;
use fvoci_store::testing::CONN_STRING_ENV;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::commit_proxy::{CommitProxy, Lost, host_of};
use crate::common::{ApiResponse, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{upload, uploaded_id};
use crate::import_notes::{ENEX_DOCTYPE, enex, enex_note_with_files};
use crate::loose_objects::{all_listed, exists, remove_doomed};
use crate::uploads::{tus_checksum, tus_create_file, tus_patch};

/// The text of the statement that records a file: the transactions these tests lose.
const RECORDS_A_FILE: &str = "INSERT INTO files (";

/// Past the settle window of an unsettled object (`WRITE_SETTLE_MILLIS`, an hour).
const PAST_THE_WINDOW: i64 = 61 * 60 * 1000;

/// Past the time of a staged blob reference's listing (`WRITING_GRACE_MILLIS`).
const PAST_THE_GRACE: i64 = WRITING_GRACE_MILLIS + 60 * 1000;

/// A server whose every connection to its database goes through a [`CommitProxy`].
async fn proxied() -> (CommitProxy, TestServer) {
    let upstream = std::env::var(CONN_STRING_ENV).expect("the database of the tests");
    let proxy = CommitProxy::start(host_of(&upstream)).await;
    let port = proxy.port();
    let ts = Setup::native()
        .configure(move |config| {
            config.database_connection = CommitProxy::through(port, &config.database_connection);
        })
        .start()
        .await
        .init_basic()
        .await;
    (proxy, ts)
}

/// The places of every file and version the database holds, one for each row.
async fn recorded_paths(ts: &TestServer) -> Vec<String> {
    ts.app
        .store()
        .system()
        .texts_unchecked("SELECT path FROM files UNION ALL SELECT path FROM file_versions")
        .await
        .expect("the files are read")
}

/// The blobs whose references count more than nothing while no file or version names
/// them: what a release that never came leaves behind.
pub(crate) async fn blobs_no_row_holds(ts: &TestServer) -> Vec<String> {
    ts.app
        .store()
        .system()
        .texts_unchecked(
            "SELECT b.blob_id::text FROM blobs b WHERE b.ref_count > 0 \
             AND NOT EXISTS (SELECT 1 FROM files f \
               WHERE f.org_id = b.org_id AND f.blob_id = b.blob_id) \
             AND NOT EXISTS (SELECT 1 FROM file_versions v \
               WHERE v.org_id = b.org_id AND v.blob_id = b.blob_id) ORDER BY 1",
        )
        .await
        .expect("the blobs are read")
}

/// Runs `request` with the next `COMMIT` of a statement holding `text` lost as `lost`,
/// checks that the `COMMIT` was the one lost, and gives back the request's status.
async fn losing(
    proxy: &CommitProxy,
    lost: Lost,
    text: &'static str,
    request: impl Future<Output = StatusCode>,
) -> StatusCode {
    proxy.lose(lost, text);
    let status = request.await;
    assert!(proxy.lost(), "the request ran `{text}` and committed it");
    status
}

/// Judges what a lost `COMMIT` left as the sweep does. With its answer lost
/// ([`Lost::Answer`]) the transaction committed: its rows hold their objects and took
/// their marks, and the sweep removes nothing. With the `COMMIT` itself lost
/// ([`Lost::Commit`]) nothing was recorded: the staged objects stay marked, kept until
/// the settle window ends and removed after it unless a live session holds them. Either
/// way every recorded file keeps its object. `records_before` is how many rows [`recorded_paths`] read before the request.
async fn judged(ts: &TestServer, lost: Lost, records_before: usize) {
    let recorded = recorded_paths(ts).await;
    let marked: Vec<String> = all_listed(ts).await.into_iter().map(|o| o.path).collect();
    match lost {
        Lost::Answer => {
            assert!(recorded.len() > records_before, "the rows were committed");
            for path in &marked {
                assert!(recorded.contains(path), "{path} is marked and recorded");
            }
        }
        Lost::Commit => {
            assert_eq!(recorded.len(), records_before, "nothing was recorded");
            assert!(!marked.is_empty(), "the staged objects are marked");
        }
    }
    let swept_early = remove_doomed(ts, now_millis()).await;
    assert_eq!(
        (swept_early.removed, swept_early.failed),
        (0, 0),
        "nothing is released before its time"
    );
    for path in &marked {
        assert!(exists(ts, path).await, "{path} is kept until judged");
    }
    // What a row or a live session (a resumable upload's) still holds is kept.
    let places: Vec<&str> = marked.iter().map(String::as_str).collect();
    let held = ts
        .app
        .store()
        .held_objects(&places, None)
        .await
        .expect("the held objects are read");
    let kept = |path: &String| lost == Lost::Answer || held.contains(path);
    let swept = remove_doomed(ts, now_millis() + PAST_THE_WINDOW).await;
    let removed = marked.iter().filter(|path| !kept(path)).count();
    assert_eq!((swept.removed, swept.failed), (removed, 0), "{lost:?}");
    for path in &marked {
        assert_eq!(exists(ts, path).await, kept(path), "{path}");
    }
    every_record_has_its_object(ts).await;
}

async fn every_record_has_its_object(ts: &TestServer) {
    for path in recorded_paths(ts).await {
        assert!(exists(ts, &path).await, "{path} is recorded and gone");
    }
}

/// The files whose staged blob references are still listed (`staged_blob_refs`).
async fn staged_listings(ts: &TestServer) -> Vec<String> {
    ts.app
        .store()
        .system()
        .texts_unchecked("SELECT file_id::text FROM staged_blob_refs ORDER BY 1")
        .await
        .expect("the listings are read")
}

/// A board with a card whose attachment is an uploaded file.
async fn board_with_attachment(ts: &TestServer) -> (String, String) {
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.txt", b"attached").await);
    let card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        created_at: 1,
        updated_at: 1,
        ..Block::default()
    };
    let card_id = crate::blocks::insert_one(&ts.client, &card).await.id;
    let mut fields = JsonMap::new();
    fields.insert("fileId".to_owned(), Value::String(file_id.clone()));
    let attachment = Block {
        id: new_id(),
        parent_id: card_id,
        container_id: board.id.clone(),
        fields,
        created_at: 1,
        updated_at: 1,
        block_type: BlockType::Attachment,
        ..Block::default()
    };
    crate::blocks::insert_one(&ts.client, &attachment).await;
    (board.id, file_id)
}

#[tokio::test]
async fn an_upload_whose_commit_is_lost_is_judged_by_the_sweep_after_the_window() {
    let (proxy, ts) = proxied().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    for lost in [Lost::Answer, Lost::Commit] {
        // Bytes of their own: an object already stored is not staged again.
        let name = format!("{lost:?}.txt");
        let bytes = format!("a file whose COMMIT is lost as {lost:?}");
        let before = recorded_paths(&ts).await.len();
        let status = losing(&proxy, lost, RECORDS_A_FILE, async {
            upload(&ts.client, &board.id, &name, bytes.as_bytes())
                .await
                .status
        })
        .await;
        assert!(status.is_server_error(), "{lost:?}: {status}");
        judged(&ts, lost, before).await;
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_resumable_upload_whose_commit_is_lost_is_judged_by_the_sweep() {
    let (proxy, ts) = proxied().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    for lost in [Lost::Answer, Lost::Commit] {
        let name = format!("{lost:?}.txt");
        let sent = format!("sent in one patch, its COMMIT lost as {lost:?}");
        let bytes = sent.as_bytes();
        let opened = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, &name, bytes.len());
        let upload_id = opened.await.header("fvoci-upload-id");
        let checksum = tus_checksum(bytes);
        let before = recorded_paths(&ts).await.len();
        let status = losing(&proxy, lost, RECORDS_A_FILE, async {
            tus_patch(
                &ts.client,
                TEST_WORKSPACE_ID,
                &upload_id,
                0,
                bytes,
                Some(&checksum),
            )
            .await
            .status
        })
        .await;
        assert!(status.is_server_error(), "{lost:?}: {status}");
        judged(&ts, lost, before).await;
    }
    ts.teardown().await;
}

/// The copies of a board: in its workspace, whose files are copied as well as they may
/// be (the copy is made, its blocks naming no file, when they are not), and to a
/// workspace, which fails with them.
#[tokio::test]
async fn copies_whose_commit_answer_is_lost_keep_the_objects_they_hold() {
    let (proxy, ts) = proxied().await;
    let (board, _) = board_with_attachment(&ts).await;
    let before = recorded_paths(&ts).await.len();
    let status = losing(&proxy, Lost::Answer, RECORDS_A_FILE, async {
        let path = format!("{TEST_WS}/containers/{board}/duplicate");
        ts.client.post_empty(&path).await.status
    })
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the files of a copy are best effort"
    );
    judged(&ts, Lost::Answer, before).await;
    let before = recorded_paths(&ts).await.len();
    let status = losing(&proxy, Lost::Answer, RECORDS_A_FILE, async {
        let path = format!("{TEST_WS}/containers/{board}/copy-to-workspace");
        let body = json!({"targetWorkspaceId": TEST_WORKSPACE_ID});
        ts.client.post(&path, &body).await.status
    })
    .await;
    assert!(status.is_server_error(), "{status}");
    judged(&ts, Lost::Answer, before).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_restored_version_whose_commit_answer_is_lost_keeps_its_object() {
    let (proxy, ts) = proxied().await;
    let (board, file) = board_with_attachment(&ts).await;
    let versions = format!("{TEST_WS}/containers/{board}/files/{file}/versions");
    let next = uploaded_id(&upload(&ts.client, &board, "next.txt", b"second").await);
    let added: ApiResponse = ts
        .client
        .post(&versions, &json!({"baseVersion": 1, "fileId": next}))
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    let before = recorded_paths(&ts).await.len();
    let status = losing(&proxy, Lost::Answer, "INSERT INTO file_versions", async {
        let restore = format!("{versions}/1/restore");
        ts.client
            .post(&restore, &json!({"baseVersion": 2}))
            .await
            .status
    })
    .await;
    assert!(status.is_server_error(), "{status}");
    judged(&ts, Lost::Answer, before).await;
    ts.teardown().await;
}

/// An import's blobs, whose references are counted before its transaction and listed
/// for its files: with its `COMMIT` lost they stay listed, and a server started again
/// within their time, which knows nothing of the import, gives them back once it has
/// passed; with the answer lost its files took the listings, and nothing is given back.
#[tokio::test]
async fn an_imports_staged_blobs_are_given_back_by_their_listings_after_a_restart() {
    for lost in [Lost::Commit, Lost::Answer] {
        let (proxy, ts) = proxied().await;
        let dir = std::env::temp_dir().join(format!("fvoci-unsettled-{}", new_id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("Recipes.enex");
        let export = enex(&enex_note_with_files(), ENEX_DOCTYPE);
        std::fs::write(&path, export).expect("the export");
        let notes = NoteImport {
            grouping: NoteGrouping::None,
            file_name: Some("Recipes.enex".to_owned()),
            ..NoteImport::default()
        };
        let importer = ts.client.me().await.id;
        proxy.lose(lost, RECORDS_A_FILE);
        let outcome = ts
            .app
            .import_notes(
                &path,
                ImportFormat::Evernote,
                TEST_WORKSPACE_ID,
                &importer,
                &notes,
            )
            .await;
        assert!(proxy.lost(), "the import's transaction was the one lost");
        assert!(outcome.is_err(), "{lost:?}");
        let staged = blobs_no_row_holds(&ts).await;
        assert_eq!(staged.is_empty(), lost == Lost::Answer, "{lost:?}");
        let listed = staged_listings(&ts).await;
        assert_eq!(listed.is_empty(), lost == Lost::Answer, "{lost:?}");
        let ts = ts.killed_and_started_again(async |_| {}).await;
        remove_doomed(&ts, now_millis() + PAST_THE_WINDOW).await;
        assert_eq!(
            blobs_no_row_holds(&ts).await,
            staged,
            "kept within their time"
        );
        assert_eq!(staged_listings(&ts).await, listed, "{lost:?}");
        for blob_id in &staged {
            let path = BlobKey::for_id(blob_id);
            assert!(exists(&ts, &path).await, "{path} is kept within its time");
        }
        remove_doomed(&ts, now_millis() + PAST_THE_GRACE).await;
        assert_eq!(
            blobs_no_row_holds(&ts).await,
            Vec::<String>::new(),
            "{lost:?}"
        );
        assert_eq!(staged_listings(&ts).await, Vec::<String>::new());
        for blob_id in &staged {
            let path = BlobKey::for_id(blob_id);
            assert!(
                !exists(&ts, &path).await,
                "{path} is given back and still stored"
            );
        }
        every_record_has_its_object(&ts).await;
        let removed = std::fs::remove_dir_all(&dir);
        ts.teardown().await;
        if let Err(error) = removed {
            panic!("{} is not removed: {error}", dir.display());
        }
    }
}

/// A run of the housekeeping that cannot give back lapsed listings is a failed one, not
/// only in its log; the next run that can gives them back.
#[tokio::test]
async fn a_run_that_cannot_give_back_lapsed_listings_is_a_failed_one() {
    let (proxy, ts) = proxied().await;
    let dir = std::env::temp_dir().join(format!("fvoci-refused-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("Recipes.enex");
    std::fs::write(&path, enex(&enex_note_with_files(), ENEX_DOCTYPE)).expect("the file");
    let notes = NoteImport {
        grouping: NoteGrouping::None,
        file_name: Some("Recipes.enex".to_owned()),
        ..NoteImport::default()
    };
    let importer = ts.client.me().await.id;
    proxy.lose(Lost::Commit, RECORDS_A_FILE);
    let outcome = ts
        .app
        .import_notes(
            &path,
            ImportFormat::Evernote,
            TEST_WORKSPACE_ID,
            &importer,
            &notes,
        )
        .await;
    assert!(
        outcome.is_err() && proxy.lost(),
        "the import's transaction was lost"
    );
    let listed = staged_listings(&ts).await;
    assert_eq!(listed.len(), 2, "both files stay listed");

    ts.execute_as_administrator(
        "CREATE FUNCTION refuses_to_give_back() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'giving back is refused'; END $$",
    )
    .await;
    ts.execute_as_administrator(
        "CREATE TRIGGER refuses_to_give_back BEFORE DELETE ON staged_blob_refs \
         FOR EACH ROW EXECUTE FUNCTION refuses_to_give_back()",
    )
    .await;
    let past = now_millis() + PAST_THE_GRACE;
    let run = ts.app.housekeeping().remove_doomed_objects(past).await;
    assert!(run.is_err(), "{run:?}");
    assert_eq!(staged_listings(&ts).await, listed);

    ts.execute_as_administrator("DROP TRIGGER refuses_to_give_back ON staged_blob_refs")
        .await;
    remove_doomed(&ts, past).await;
    assert_eq!(staged_listings(&ts).await, Vec::<String>::new());
    let removed = std::fs::remove_dir_all(&dir);
    ts.teardown().await;
    if let Err(error) = removed {
        panic!("{} is not removed: {error}", dir.display());
    }
}
