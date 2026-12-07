//! The names of the entries of an archive: every stored name a database holds goes into a
//! backup under one every system takes, and two entries of one name once composed (NFC)
//! refuse an import, whichever it is.

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read as _, Write as _};

use fvoci_model::{Block, BlockType, Container, FileRecord, JsonMap, is_portable_path, new_id};
use fvoci_server::app::{ChangeNotification, ImportFormat};
use reqwest::StatusCode;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization as _;
use zip::write::SimpleFileOptions;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::export::{board_with_card, boards_of, export_board, first_card_id, import};

/// A file as a client sent it, the stored name an older server gave it (`{secret}` for
/// the one it made), and the entry an export writes it under (`{secret}` likewise).
const ODD: [(&str, &str, &str); 7] = [
    ("report.", "{secret}.", "{secret}"),
    ("notes ", "notes ", "notes"),
    ("NUL.pdf", "NUL.pdf", "_NUL.pdf"),
    ("A_B.PDF", "A_B.PDF", "A_B.PDF"),
    ("a_b.pdf", "a_b.pdf", "a_b-2.pdf"),
    ("a:b.pdf", "a:b.pdf", "a_b-3.pdf"),
    ("c.jsonl", "container.jsonl.", "container-2.jsonl"),
];

/// A block of `board` below `parent_id`: an attachment of `file`, or a card whose body
/// shows `files` as images.
fn block_of(board: &Container, parent_id: &str, kind: BlockType, files: &[&str]) -> Block {
    let mut block = Block {
        id: new_id(),
        container_id: board.id.clone(),
        parent_id: parent_id.to_owned(),
        block_type: kind,
        title: "shows the odd names".to_owned(),
        created_at: 1,
        updated_at: 1,
        ..Block::default()
    };
    if kind == BlockType::Attachment {
        let mut fields = JsonMap::new();
        fields.insert("fileId".to_owned(), files[0].into());
        block.fields = fields;
    } else {
        let images: Vec<Value> = files
            .iter()
            .map(|file| json!({"type": "image", "attrs": {"fileId": file}}))
            .collect();
        block.body = Some(
            serde_json::from_value(json!({"type": "doc", "content": images})).expect("a body"),
        );
    }
    block
}

/// The files of `card_id` of `board_id`, by name, each with its bytes.
async fn files_of_card(
    ts: &TestServer,
    board_id: &str,
    card_id: &str,
) -> BTreeMap<String, Vec<u8>> {
    let listed: Vec<Value> = ts
        .client
        .get(&format!(
            "{TEST_WS}/boards/{board_id}/cards/{card_id}/files"
        ))
        .await
        .ok_json();
    let mut files = BTreeMap::new();
    for file in listed {
        let id = file["fileId"].as_str().expect("a fileId");
        let download = ts
            .client
            .get(&format!("{TEST_WS}/containers/{board_id}/files/{id}"))
            .await;
        download.check_ok();
        let name = file["name"].as_str().expect("a name").to_owned();
        files.insert(name, download.body);
    }
    files
}

/// A board whose card has a file of each of [`ODD`], stored under the odd name an older
/// server gave it, and whose second card's body shows two of them; and the entry of each
/// file, by the name it was sent with.
async fn board_of_odd_names(ts: &TestServer) -> (Container, BTreeMap<String, &'static str>) {
    let board = board_with_card(ts, TEST_WORKSPACE_ID).await;
    let card_id = first_card_id(&ts.client, &board.id).await;
    let mut stored = Vec::new();
    let mut entries = BTreeMap::new();
    for (sent, odd, entry) in ODD {
        let made = crate::files::uploaded_id(
            &crate::files::upload(&ts.client, &board.id, sent, sent.as_bytes()).await,
        );
        assert!(is_portable_path(&made), "{sent:?}: {made:?}");
        let secret = made.split('.').next().expect("a secret").to_owned();
        let odd = odd.replace("{secret}", &secret);
        // A second record of the same object, under the odd name, within the wall.
        let store = ts.app.store();
        let record = store
            .get_file_record(&board.id, &made)
            .await
            .expect("a record");
        let record = FileRecord {
            id: new_id(),
            stored_name: odd.clone(),
            blob_id: None,
            ..record
        };
        store.save_file_record(&record).await.expect("the odd name");
        entries.insert(entry.replace("{secret}", &secret), sent);
        stored.push(odd);
    }
    let mut blocks: Vec<Block> = stored
        .iter()
        .map(|odd| block_of(&board, &card_id, BlockType::Attachment, &[odd]))
        .collect();
    blocks.push(block_of(
        &board,
        "",
        BlockType::Card,
        &[&stored[2], &stored[4]],
    ));
    ts.app
        .insert_blocks_unchecked(
            &mut blocks,
            &ts.stranger().await,
            ChangeNotification::Suppress,
        )
        .await
        .expect("the blocks are stored");
    (board, entries)
}

/// The entries of the folder of `board_id` in `archive`, but its `container.jsonl`, each
/// with its bytes; and the lines of its `container.jsonl`.
fn folder_of(archive: &[u8], board_id: &str) -> (BTreeMap<String, Vec<u8>>, Vec<Value>) {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).expect("an archive");
    let prefix = format!("{board_id}/");
    let mut written = BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("an entry");
        let full = file.name().expect("a name").into_owned();
        let Some(name) = full.strip_prefix(&prefix).map(str::to_owned) else {
            continue;
        };
        assert!(is_portable_path(&full), "{full:?}");
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).expect("its bytes");
        written.insert(name, bytes);
    }
    let lines = written
        .remove("container.jsonl")
        .expect("the board's lines");
    let lines = std::str::from_utf8(&lines)
        .expect("text")
        .lines()
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();
    (written, lines)
}

/// The files the blocks of `lines` show: an attachment's, and the images of a body.
fn shown_by(lines: &[Value]) -> HashSet<String> {
    lines
        .iter()
        .flat_map(|line| match line["data"]["fields"]["fileId"].as_str() {
            Some(file) => vec![file.to_owned()],
            None => line["data"]["body"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|node| node["attrs"]["fileId"].as_str().map(str::to_owned))
                .collect(),
        })
        .collect()
}

/// `sent`, each name with its bytes, which are the name.
fn sent_files<'a>(sent: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, Vec<u8>> {
    sent.into_iter()
        .map(|name| (name.to_owned(), name.as_bytes().to_vec()))
        .collect()
}

/// A database an older server filled holds stored names no system takes as they are: a
/// trailing dot or space, a reserved stem, a colon beside its projection, two names alike
/// but for case, and one that is `container.jsonl` but for a dot. The backup is made all
/// the same, each file under an entry of its own every system takes, and the blocks and
/// `fileNames` name the entries: imported, every card shows its files, with their names
/// and bytes.
#[tokio::test]
async fn a_backup_takes_every_stored_name_a_database_holds() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, entries) = board_of_odd_names(&ts).await;

    let export = export_board(&ts.client, &board).await;
    export.check_ok();
    let (written, lines) = folder_of(&export.body, &board.id);
    let expected: BTreeMap<String, Vec<u8>> = entries
        .iter()
        .map(|(entry, sent)| (entry.clone(), sent.as_bytes().to_vec()))
        .collect();
    assert_eq!(written, expected, "each file once, under its entry");
    let file_names: BTreeMap<String, String> =
        serde_json::from_value(lines[0]["data"]["fileNames"].clone()).expect("fileNames");
    let sent_names: BTreeMap<String, String> = entries
        .iter()
        .map(|(entry, sent)| (entry.clone(), (*sent).to_owned()))
        .collect();
    assert_eq!(file_names, sent_names, "fileNames by entry: {}", lines[0]);
    let entry_names: HashSet<String> = entries.keys().cloned().collect();
    assert_eq!(
        shown_by(&lines[1..]),
        entry_names,
        "the blocks show the entries"
    );

    let before: HashSet<String> = boards_of(&ts).await.into_iter().map(|b| b.id).collect();
    import(&ts.client, TEST_WORKSPACE_ID, &export.body)
        .await
        .check_ok();
    let imported = boards_of(&ts)
        .await
        .into_iter()
        .find(|b| !before.contains(&b.id))
        .expect("the imported board");
    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards", imported.id))
        .await
        .ok_json();
    let mut by_title = BTreeMap::new();
    for card in &cards {
        let id = card["id"].as_str().expect("an id");
        let title = card["title"].as_str().expect("a title").to_owned();
        by_title.insert(title, files_of_card(&ts, &imported.id, id).await);
    }
    assert_eq!(
        by_title,
        BTreeMap::from([
            (
                "a card for export".to_owned(),
                sent_files(ODD.map(|(sent, _, _)| sent))
            ),
            (
                "shows the odd names".to_owned(),
                sent_files([ODD[2].0, ODD[4].0])
            ),
        ]),
        "imported, each card shows its files by the names they were sent with"
    );
    ts.teardown().await;
}

/// A native archive of `entries` beside one board's lines, in the folder `b1`.
fn native_archive(entries: &[String]) -> Vec<u8> {
    let lines = [
        json!({"type": "container", "data": {"id": "b1", "workspaceId": TEST_WORKSPACE_ID,
            "visibility": "private", "title": "b1", "createdAt": 1, "updatedAt": 1}}),
        json!({"type": "block", "data": {"id": "c1", "containerId": "b1", "type": "card",
            "title": "card", "createdAt": 1, "updatedAt": 1}}),
    ];
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    writer.start_file("version.json", options).expect("start");
    writer
        .write_all(br#"{"version":1,"date":1}"#)
        .expect("write");
    writer
        .start_file("b1/container.jsonl", options)
        .expect("start");
    for line in lines {
        writer
            .write_all(format!("{line}\n").as_bytes())
            .expect("write");
    }
    for entry in entries {
        writer
            .start_file(format!("b1/{entry}"), options)
            .expect("start");
        writer.write_all(entry.as_bytes()).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

/// `name` with each character outside ASCII as its code point, as a refusal names it.
fn spelled(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                c.escape_unicode().to_string()
            }
        })
        .collect()
}

/// A native archive made on Linux can hold `café.pdf` written composed and decomposed side
/// by side: the import would keep one of the two under the one name the server knows them
/// by. It is refused with `archive_entries_collide`, naming both, and nothing is stored.
#[tokio::test]
async fn a_native_archive_of_two_entries_of_one_composed_name_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let composed = "caf\u{e9}.pdf".to_owned();
    let decomposed: String = composed.nfd().collect();
    let before = boards_of(&ts).await.len();
    for pair in [
        [composed.clone(), decomposed.clone()],
        [decomposed.clone(), composed.clone()],
    ] {
        let answer = import(&ts.client, TEST_WORKSPACE_ID, &native_archive(&pair)).await;
        answer.check_status(StatusCode::BAD_REQUEST);
        let problem = answer.check_problem();
        assert_eq!(problem["reason"], "archive_entries_collide", "{problem}");
        let detail = problem["detail"].as_str().expect("a detail");
        for written in &pair {
            assert!(
                detail.contains(&spelled(&format!("b1/{written}"))),
                "{detail}"
            );
        }
    }
    let alone = import(
        &ts.client,
        TEST_WORKSPACE_ID,
        &native_archive(&[decomposed]),
    )
    .await;
    alone.check_ok();
    assert_eq!(
        boards_of(&ts).await.len(),
        before + 1,
        "only the archive of one entry"
    );
    ts.teardown().await;
}

/// A Notion export zipped on Linux can hold a page, or a file beside one, written
/// composed and decomposed: refused with `archive_entries_collide`, nothing stored.
#[tokio::test]
async fn a_bundle_of_two_entries_of_one_composed_name_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer = ts.client.me().await.id;
    let dir = std::env::temp_dir().join(format!("fvoci-archive-names-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let before = boards_of(&ts).await.len();
    for composed in ["Export/caf\u{e9} abc123.md", "Export/caf\u{e9}/사진.png"] {
        let decomposed: String = composed.nfd().collect();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for name in ["Export/index.md", composed, &decomposed] {
            writer.start_file(name, options).expect("start");
            writer.write_all(b"# page").expect("write");
        }
        let path = dir.join("notion.zip");
        std::fs::write(&path, writer.finish().expect("finish").into_inner()).expect("written");
        let refused = ts
            .app
            .import_external_archive(&path, ImportFormat::Notion, TEST_WORKSPACE_ID, &importer)
            .await
            .expect_err("two entries of one path");
        assert_eq!(
            refused.reason().map(fvoci_server::error::Reason::as_str),
            Some("archive_entries_collide"),
            "{composed}: {refused}"
        );
        let detail = refused.to_string();
        assert!(
            detail.contains(&spelled(composed)) && detail.contains(&spelled(&decomposed)),
            "{detail}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(boards_of(&ts).await.len(), before, "nothing stored");
    ts.teardown().await;
}

/// The titles people write in the pages of a bundle (the flag of Scotland, a soft hyphen,
/// a word joiner, a Hangul filler, a blank Braille pattern), and a link to one of them, as
/// master took them: a title is a block's.
const TITLES: [&str; 5] = [
    "Export/\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F} trip.md",
    "Export/Plan\u{AD}ning.md",
    "Export/Q\u{2060}3.md",
    "Export/\u{3164}\u{3164}.md",
    "Export/Braille \u{2800}.md",
];

/// A Notion export of `index.md`, which says `index`, and `entries`, each saying `# page`.
fn notion_bundle(dir: &std::path::Path, index: &str, entries: &[&str]) -> std::path::PathBuf {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    writer
        .start_file("Export/index.md", options)
        .expect("start");
    writer.write_all(index.as_bytes()).expect("write");
    for &name in entries {
        writer.start_file(name, options).expect("start");
        writer.write_all(b"# page").expect("write");
    }
    let path = dir.join(format!("notion-{}.zip", new_id()));
    std::fs::write(&path, writer.finish().expect("finish").into_inner()).expect("written");
    path
}

/// A bundle takes every title a page may have, and refuses what hides or turns a path, or
/// a file's name a file may not have, naming the entry: so the user finds what to rename.
#[tokio::test]
async fn a_bundle_takes_the_titles_people_write_and_names_the_entry_it_refuses() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer = ts.client.me().await.id;
    let dir = std::env::temp_dir().join(format!("fvoci-bundle-titles-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let link = "# index\n\n[planning](Plan%C2%ADning.md)\n";
    let taken = ts
        .app
        .import_external_archive(
            &notion_bundle(&dir, link, &TITLES),
            ImportFormat::Notion,
            TEST_WORKSPACE_ID,
            &importer,
        )
        .await
        .expect("the titles are taken");
    assert_eq!(taken.imported.pages, 1 + TITLES.len(), "{taken:?}");
    let image = "# index\n\n![chart](chart%C2%AD.png)\n";
    for (index, entries, entry) in [
        (
            link,
            &["Export/turn\u{202E}ed.md"][..],
            "Export/turn\u{202E}ed.md",
        ),
        (image, &["Export/chart\u{AD}.png"], "Export/chart\u{AD}.png"),
    ] {
        let path = notion_bundle(&dir, index, entries);
        let refused = ts
            .app
            .import_external_archive(&path, ImportFormat::Notion, TEST_WORKSPACE_ID, &importer)
            .await
            .expect_err("refused");
        let detail = refused.to_string();
        assert!(detail.contains(&spelled(entry)), "{entry:?}: {detail}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    ts.teardown().await;
}
