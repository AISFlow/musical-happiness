//! A file that an attachment names and the storage no longer has: the archive lists it
//! as missing, and an import takes the board without it.

use std::io::{Cursor, Write as _};

use fvoci_model::{Container, ContainerVisibility};
use fvoci_server::auth::secret::new_secret;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::{
    attachment, exported, file_path, first_card, imported, lines_of, make_card, names_in,
    stored_as_they_are, unzip, upload,
};
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

/// A board whose card shows a file there is and one whose object is gone, its record
/// kept, and whose attachment names a file of no record.
struct MissingFiles {
    board: Container,
    present: String,
    gone: String,
    unrecorded: String,
}

async fn board_with_missing_files(ts: &TestServer) -> MissingFiles {
    let private = ContainerVisibility::Private;
    let board = ts.create_board(TEST_WORKSPACE_ID, private).await;
    let present = upload(ts, &board, "here.png", b"here").await;
    let gone = upload(ts, &board, "gone.png", b"gone").await;
    let record = ts.app.store().get_file_record(&board.id, &gone).await;
    let record = record.expect("the record of the file whose object goes");
    let deleted = ts.app.files().delete(&record.path).await;
    deleted.expect("its object goes");
    let unrecorded = format!("{}.png", new_secret());
    let body = json!({"type": "doc", "content": [
        {"type": "image", "attrs": {"fileId": present}},
        {"type": "image", "attrs": {"fileId": gone}},
    ]});
    let card = make_card(ts, &board, json!({"title": "Card", "body": body})).await;
    let naming = attachment(&board, &card.id, Some(&unrecorded));
    stored_as_they_are(ts, &mut [naming]).await;
    MissingFiles {
        board,
        present,
        gone,
        unrecorded,
    }
}

/// A file a block shows that is not there to be exported, its object gone or its record
/// never made, gets no entry: the board's line lists it in `missingFiles` and leaves it
/// out of `fileNames`. An import stores no file for it, also when an entry of its name
/// was put into the archive after all, and what showed it shows no file: an empty
/// paragraph in a body, the empty name in an attachment.
async fn a_missing_file_is_listed_and_imported_as_missing(ts: &TestServer) {
    let MissingFiles {
        board,
        present,
        gone,
        unrecorded,
    } = board_with_missing_files(ts).await;
    let id = &board.id;
    let archive = exported(ts, &board).await;
    let mut zip = unzip(&archive);
    let mut expected = vec![
        "version.json".to_owned(),
        format!("{id}/container.jsonl"),
        format!("{id}/{present}"),
    ];
    expected.sort_unstable();
    assert_eq!(names_in(&zip), expected, "no entry for a missing file");
    let line = lines_of(&mut zip, &board).remove(0);
    let names = json!({ present.as_str(): "here.png" });
    assert_eq!(line["data"]["fileNames"], names, "{line}");
    let missing = line["data"]["missingFiles"].clone();
    let mut missing: Vec<String> = serde_json::from_value(missing).expect("a list");
    missing.sort_unstable();
    let mut expected = [gone.as_str(), unrecorded.as_str()];
    expected.sort_unstable();
    assert_eq!(missing, expected, "{line}");

    // The same archive, and the same with an entry for the missing file put back.
    let with_entry = with_extra_entry(&archive, &format!("{id}/{gone}"));
    for archive in [archive, with_entry] {
        imported_without(ts, &archive, [&gone, &unrecorded]).await;
    }
}

/// Imports `archive` of [`board_with_missing_files`] and checks the new board: the
/// present file is shown and there, the missing ones neither shown nor recorded.
async fn imported_without(ts: &TestServer, archive: &[u8], missing: [&str; 2]) {
    let copy = imported(ts, TEST_WORKSPACE_ID, archive).await;
    let card = first_card(&ts.client, &copy.id).await;
    let content = &card["body"]["content"];
    assert_eq!(content[0]["type"], "image", "the present file: {content}");
    let present = content[0]["attrs"]["fileId"].as_str().expect("a file");
    let file = ts.client.get(&file_path(&copy, present)).await;
    file.check_ok();
    let shown = &content[1]["type"];
    assert_eq!(shown, "paragraph", "the missing file: {content}");
    let card_id = card["id"].as_str().expect("a card has an id");
    let path = format!("{TEST_WS}/boards/{}/cards/{card_id}/attachments", copy.id);
    let attachments: Vec<Value> = ts.client.get(&path).await.ok_json();
    assert_eq!(attachments[0]["fields"]["fileId"], "", "{attachments:?}");
    for name in missing {
        let missing = ts.app.store().get_file_record(&copy.id, name).await;
        assert!(missing.is_err(), "no record of {name}: {missing:?}");
    }
}

/// `archive` with one more entry, `name`, holding a few bytes.
fn with_extra_entry(archive: &[u8], name: &str) -> Vec<u8> {
    let mut source = unzip(archive);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let entry = source.by_index_raw(index).expect("an entry");
        writer.raw_copy_file(entry).expect("copied");
    }
    let options = SimpleFileOptions::default();
    writer.start_file(name, options).expect("start");
    writer.write_all(b"not the file").expect("write");
    writer.finish().expect("finish").into_inner()
}

#[tokio::test]
async fn a_missing_file_is_listed_in_the_archive_and_imported_as_missing() {
    let ts = Setup::native().start().await.init_basic().await;
    a_missing_file_is_listed_and_imported_as_missing(&ts).await;
    ts.teardown().await;
}

#[tokio::test]
#[ignore = "needs an S3-compatible server; see tests/storage.rs"]
async fn with_s3_a_missing_file_is_listed_in_the_archive_and_imported_as_missing() {
    let ts = crate::uploads::s3_server().await;
    a_missing_file_is_listed_and_imported_as_missing(&ts).await;
    ts.teardown().await;
}
