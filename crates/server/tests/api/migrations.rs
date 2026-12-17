//! PG18 API integration tests for the Soft-Landing Migration Wizard Hub
//! (`POST /w/{workspaceId}/migrations/{inspect,commit}`).

use std::io::{Cursor, Write as _};

use base64::Engine as _;
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, ContainersAndBlocks,
    WorkspaceRole, new_id,
};
use fvoci_store::{BlockFilter, NewContainers, Paging, StoreError};
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};

/// Uploads bytes via TUS v1.0.0 (`purpose=import`) and returns the `uploadId`.
async fn upload_tus_import(
    client: &Client,
    workspace_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let meta = format!(
        "purpose {},filename {}",
        b64.encode("import"),
        b64.encode(file_name),
    );
    let opened = Client::send(
        client
            .request(Method::POST, &format!("/w/{workspace_id}/uploads"))
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", bytes.len().to_string())
            .header("Upload-Metadata", meta),
    )
    .await;
    opened.check_created();
    let upload_id = opened.header("fvoci-upload-id");
    let digest = b64.encode(Sha256::digest(bytes));
    Client::send(
        client
            .request(
                Method::PATCH,
                &format!("/w/{workspace_id}/uploads/{upload_id}"),
            )
            .header("Tus-Resumable", "1.0.0")
            .header("Content-Type", "application/offset+octet-stream")
            .header("Upload-Offset", "0")
            .header("Upload-Checksum", format!("sha256 {digest}"))
            .body(bytes.to_vec()),
    )
    .await
    .check_no_content();
    upload_id
}

async fn inspect_upload(client: &Client, upload_id: &str) -> Value {
    client
        .post(
            &format!("{TEST_WS}/migrations/inspect"),
            &json!({ "uploadId": upload_id }),
        )
        .await
        .ok_json()
}

async fn commit_upload(client: &Client, body: &Value) -> Value {
    client
        .post(&format!("{TEST_WS}/migrations/commit"), body)
        .await
        .ok_json()
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, opts).expect("start zip entry");
        writer.write_all(bytes).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn minimal_docx(heading: &str, paragraph: &str) -> Vec<u8> {
    let content_types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>
    <w:p><w:r><w:t>{paragraph}</w:t></w:r></w:p>
  </w:body>
</w:document>"#
    );
    build_zip(&[
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("word/document.xml", doc.as_bytes()),
    ])
}

fn sample_notion_zip() -> Vec<u8> {
    build_zip(&[
        (
            "Team Export 0123456789abcdef0123456789abcdef/Onboarding 11111111222222223333333344444444.md",
            b"---\nauthor: minji\n---\n# Onboarding\n\nWelcome!\n\n![Logo](assets/logo.png)\n",
        ),
        (
            "Team Export 0123456789abcdef0123456789abcdef/assets/logo.png",
            b"\x89PNG\r\n\x1a\nfake",
        ),
        (
            "Team Export 0123456789abcdef0123456789abcdef/Roadmap aaaaaaaabbbbbbbbccccccccdddddddd.csv",
            b"Name,Status,Created by\nLaunch Hub,In Progress,Unmapped Colleague\nWrite Docs,Todo,minji\n",
        ),
    ])
}

#[tokio::test]
async fn notion_zip_inspect_is_zero_mutation_and_commit_creates_wiki_and_board_launchpad() {
    let ts = Setup::native().start().await.init_basic().await;
    let teammate_me = ts.add_user("minji").await.me().await;
    let notion_zip = sample_notion_zip();

    let before: Vec<Container> = ts
        .client
        .get(&format!("{TEST_WS}/containers"))
        .await
        .ok_json();
    let upload_id =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "notion.zip", &notion_zip).await;
    let inspected = inspect_upload(&ts.client, &upload_id).await;
    assert_eq!(inspected["detectedFormat"], "notion");
    assert_eq!(inspected["conceptBridgeKey"], "notion");
    assert_eq!(inspected["targetModules"], json!(["board", "wiki"]));
    assert_eq!(inspected["estimatedItems"], 3);
    assert_eq!(inspected["attachmentCount"], 1);

    let mid: Vec<Container> = ts
        .client
        .get(&format!("{TEST_WS}/containers"))
        .await
        .ok_json();
    assert_eq!(mid.len(), before.len());

    let minji_author = inspected["detectedAuthors"]
        .as_array()
        .expect("authors")
        .iter()
        .find(|a| a["displayName"] == "minji")
        .expect("detected minji");
    assert_eq!(minji_author["suggestedMemberId"], teammate_me.id);
    let minji_key = minji_author["externalKey"].as_str().expect("key");

    let committed = commit_upload(
        &ts.client,
        &json!({
            "uploadId": upload_id,
            "format": "notion",
            "authorMap": { minji_key: teammate_me.id },
            "skipDuplicates": true,
        }),
    )
    .await;
    assert_eq!(committed["summary"]["imported"]["wikis"], 1);
    assert_eq!(committed["summary"]["imported"]["boards"], 1);
    assert_eq!(committed["summary"]["imported"]["files"], 1);

    let created = committed["createdContainers"].as_array().expect("created");
    let wiki_id = created
        .iter()
        .find(|c| c["kind"] == "wiki")
        .and_then(|c| c["id"].as_str())
        .expect("wiki created");
    let board_id = created
        .iter()
        .find(|c| c["kind"] == "board")
        .and_then(|c| c["id"].as_str())
        .expect("board created");

    let wiki_blocks = ts
        .app
        .store()
        .get_blocks(&BlockFilter::container(wiki_id))
        .await
        .expect("wiki blocks");
    assert_eq!(wiki_blocks[0].created_by, teammate_me.id);

    let importer_id = ts.client.me().await.id;
    let board_blocks = ts
        .app
        .store()
        .get_blocks(&BlockFilter::container(board_id))
        .await
        .expect("board blocks");
    let launch_card = board_blocks
        .iter()
        .find(|b| b.title == "Launch Hub")
        .expect("launch card");
    assert_eq!(launch_card.created_by, importer_id);
    assert!(
        launch_card
            .body
            .as_ref()
            .is_some_and(|b| b.text().contains("가져옴: Unmapped Colleague"))
    );
    ts.teardown().await;
}

fn sample_trello_export() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "name": "Sprint Backlog",
        "desc": "Team sprint board",
        "members": [
            { "id": "m-alice", "fullName": "Alice", "username": "alice" },
            { "id": "m-ext", "fullName": "Former Contractor", "username": "contractor" }
        ],
        "lists": [
            { "id": "l-todo", "name": "Todo", "closed": false, "pos": 1.0 },
            { "id": "l-arch", "name": "Old List", "closed": true, "pos": 2.0 }
        ],
        "cards": [{
            "id": "c-1",
            "name": "Ship Wizard",
            "desc": "Build `/migrate` page",
            "closed": false,
            "idList": "l-todo",
            "pos": 1.0,
            "idMembers": ["m-alice"],
            "attachments": [{ "name": "Spec", "url": "https://example.com/spec.pdf" }]
        }],
        "actions": [
            {
                "type": "commentCard",
                "date": "2026-11-01T10:00:00.000Z",
                "data": { "text": "Ready for review", "card": { "id": "c-1" } },
                "memberCreator": { "id": "m-alice", "fullName": "Alice", "username": "alice" }
            },
            {
                "type": "commentCard",
                "date": "2026-11-01T11:00:00.000Z",
                "data": { "text": "Legacy note", "card": { "id": "c-1" } },
                "memberCreator": { "id": "m-ext", "fullName": "Former Contractor", "username": "contractor" }
            }
        ]
    }))
    .expect("trello json")
}

#[tokio::test]
async fn trello_json_multipart_inspect_and_author_mapped_commit_with_duplicate_skip() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice_me = ts.add_user("alice").await.me().await;
    let trello_json = sample_trello_export();
    let part = Part::bytes(trello_json.clone()).file_name("sprint.json");
    let inspected: Value = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/migrations/inspect"))
            .multipart(Form::new().part("file", part)),
    )
    .await
    .ok_json();
    assert_eq!(inspected["detectedFormat"], "trello");
    assert_eq!(inspected["conceptBridgeKey"], "trello_jira_linear");
    assert_eq!(inspected["estimatedItems"], 3);
    assert_eq!(inspected["attachmentCount"], 1);
    assert_ne!(inspected["warnings"].as_array().expect("warnings").len(), 0);

    let upload_1 =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "sprint.json", &trello_json).await;
    let committed = commit_upload(
        &ts.client,
        &json!({
            "uploadId": upload_1,
            "authorMap": { "trello:m-alice": alice_me.id },
        }),
    )
    .await;
    let board_id = committed["createdContainers"][0]["id"]
        .as_str()
        .expect("board id");
    let importer_id = ts.client.me().await.id;
    let blocks = ts
        .app
        .store()
        .get_blocks(&BlockFilter::container(board_id))
        .await
        .expect("blocks");
    let card = blocks
        .iter()
        .find(|b| b.title == "Ship Wizard")
        .expect("card");
    assert_eq!(card.created_by, alice_me.id);
    assert_eq!(
        card.modified_by, importer_id,
        "mapped card must preserve authenticated importer as modified_by"
    );
    let events = ts
        .app
        .store()
        .card_events(
            &card.id,
            Paging {
                page: 0,
                per_page: std::num::NonZeroU32::new(50).expect("non-zero"),
            },
        )
        .await
        .expect("card events");
    assert!(
        !events.is_empty()
            && events
                .iter()
                .all(|ev| ev.actor_id.as_deref() == Some(importer_id.as_str())),
        "card_events actor_id must record the importer, not the mapped author"
    );
    let comments: Vec<_> = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Comment)
        .collect();
    assert_eq!(comments.len(), 2);
    assert!(
        comments
            .iter()
            .any(|c| c.created_by == alice_me.id && c.modified_by == importer_id)
    );
    assert!(comments.iter().any(|c| {
        c.created_by == importer_id
            && c.modified_by == importer_id
            && c.body
                .as_ref()
                .is_some_and(|b| b.text().contains("가져옴: Former Contractor"))
    }));

    let upload_2 =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "sprint.json", &trello_json).await;
    let dup_commit = commit_upload(
        &ts.client,
        &json!({ "uploadId": upload_2, "skipDuplicates": true }),
    )
    .await;
    assert_eq!(dup_commit["createdContainers"], json!([]));
    assert_eq!(
        dup_commit["summary"]["skipped"].as_array().map(Vec::len),
        Some(2)
    );
    ts.teardown().await;
}

#[tokio::test]
async fn obsidian_docx_csv_and_fvoci_formats_sniff_and_commit() {
    let ts = Setup::native().start().await.init_basic().await;

    let obsidian_zip = build_zip(&[
        (".obsidian/app.json", br#"{"vimMode":false}"#),
        ("Daily/2026-12-08.md", b"# Today\n\nLinked to [[Ideas]].\n"),
        ("Ideas.md", b"# Ideas\n\nCalm migration hub #ux\n"),
    ]);
    let obs_upload = upload_tus_import(
        &ts.client,
        TEST_WORKSPACE_ID,
        "Research Vault.zip",
        &obsidian_zip,
    )
    .await;
    let obs_inspect = inspect_upload(&ts.client, &obs_upload).await;
    assert_eq!(obs_inspect["detectedFormat"], "obsidian");
    let obs_commit = commit_upload(&ts.client, &json!({ "uploadId": obs_upload })).await;
    assert_eq!(
        obs_commit["createdContainers"][0]["title"],
        "Research Vault"
    );
    assert_eq!(obs_commit["createdContainers"][0]["kind"], "wiki");
    assert_eq!(obs_commit["summary"]["format"], "obsidian");
    // The vault's own converter reads it: its settings folder is told of as left out.
    let skipped = obs_commit["summary"]["skipped"].to_string();
    assert!(skipped.contains("hidden vault metadata"), "{obs_commit}");

    let docx = minimal_docx("주간 회의록", "소프트 랜딩 마법사 점검");
    let doc_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "주간회의록.docx", &docx).await;
    let doc_inspect = inspect_upload(&ts.client, &doc_upload).await;
    assert_eq!(doc_inspect["detectedFormat"], "document");
    assert_eq!(doc_inspect["conceptBridgeKey"], "confluence_office");
    let doc_commit = commit_upload(&ts.client, &json!({ "uploadId": doc_upload })).await;
    assert_eq!(doc_commit["createdContainers"][0]["kind"], "wiki");
    assert_eq!(doc_commit["summary"]["imported"]["pages"], 1);
    assert_eq!(doc_commit["summary"]["format"], "document");

    let csv_bytes = b"Title,Stage,Due\nTask A,Doing,2026-12-10\nTask B,Done,2026-12-12\n";
    let csv_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "tracker.csv", csv_bytes).await;
    let csv_inspect = inspect_upload(&ts.client, &csv_upload).await;
    assert_eq!(csv_inspect["detectedFormat"], "spreadsheet");
    assert_eq!(csv_inspect["estimatedItems"], 2);
    let csv_commit = commit_upload(&ts.client, &json!({ "uploadId": csv_upload })).await;
    assert_eq!(csv_commit["createdContainers"][0]["kind"], "board");
    assert_eq!(csv_commit["summary"]["imported"]["cards"], 2);
    assert_eq!(csv_commit["summary"]["format"], "spreadsheet");

    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let fvoci_bytes = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/archive/export", board.id))
        .await
        .body;
    let fvoci_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "backup.fvoci", &fvoci_bytes).await;
    assert_eq!(
        inspect_upload(&ts.client, &fvoci_upload).await["detectedFormat"],
        "fvoci"
    );
    let fvoci_commit = commit_upload(&ts.client, &json!({ "uploadId": fvoci_upload })).await;
    assert_eq!(fvoci_commit["summary"]["imported"]["boards"], 1);
    ts.teardown().await;
}

#[tokio::test]
async fn malicious_migration_zips_refuse_traversal_symlinks_and_zip_bombs() {
    let ts = Setup::native().start().await.init_basic().await;

    let traversal_zip = build_zip(&[("../escape.md", b"# Escape")]);
    let traversal_resp = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/migrations/inspect"))
            .multipart(Form::new().part("file", Part::bytes(traversal_zip).file_name("evil.zip"))),
    )
    .await;
    assert_eq!(traversal_resp.status.as_u16(), 400);

    let mut sym_writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let sym_opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    sym_writer
        .add_symlink("link.md", "/etc/passwd", sym_opts)
        .expect("sym");
    let sym_zip = sym_writer.finish().expect("finish").into_inner();
    let sym_resp = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/migrations/inspect"))
            .multipart(Form::new().part("file", Part::bytes(sym_zip).file_name("sym.zip"))),
    )
    .await;
    assert_eq!(sym_resp.status.as_u16(), 400);

    let bomb_zip = build_zip(&[("huge.md", &vec![b'0'; 1024 * 1024])]);
    let bomb_upload = upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "bomb.zip", &bomb_zip).await;
    let bomb_inspect = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/inspect"),
            &json!({ "uploadId": bomb_upload }),
        )
        .await;
    assert_eq!(bomb_inspect.status.as_u16(), 413);
    let bomb_commit = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/commit"),
            &json!({ "uploadId": bomb_upload }),
        )
        .await;
    assert_eq!(bomb_commit.status.as_u16(), 413);
    ts.teardown().await;
}

fn fvoci_board_entry(board_id: &str, title: &str) -> Vec<u8> {
    let line = json!({
        "type": "container",
        "data": {
            "id": board_id,
            "workspaceId": TEST_WORKSPACE_ID,
            "kind": "board",
            "title": title,
            "visibility": "private",
            "minimumRole": "editor",
        }
    });
    format!("{line}\n").into_bytes()
}

#[tokio::test]
async fn fvoci_skip_duplicates_validates_header_and_skips_partial_duplicates_cleanly() {
    let ts = Setup::native().start().await.init_basic().await;
    let existing = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let existing_title = existing.title.clone();

    // 1) Corrupt archive missing version.json must fail 400 even when skipDuplicates=true matches existing title.
    let corrupt_zip = build_zip(&[(
        "b1/container.jsonl",
        &fvoci_board_entry(&new_id(), &existing_title),
    )]);
    let corrupt_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "corrupt.fvoci", &corrupt_zip).await;
    let corrupt_res = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/commit"),
            &json!({ "uploadId": corrupt_upload, "format": "fvoci", "skipDuplicates": true }),
        )
        .await;
    assert_eq!(corrupt_res.status.as_u16(), 400);

    // 2) Mixed archive (1 existing board + 1 new board) with skipDuplicates=true skips ONLY the existing board.
    let version = br#"{"version":0,"date":1700000000000}"#;
    let mixed_zip = build_zip(&[
        ("version.json", version),
        (
            "b1/container.jsonl",
            &fvoci_board_entry(&new_id(), &existing_title),
        ),
        (
            "b2/container.jsonl",
            &fvoci_board_entry(&new_id(), "Brand New Board"),
        ),
    ]);
    let mixed_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "mixed.fvoci", &mixed_zip).await;
    let mixed_commit = commit_upload(
        &ts.client,
        &json!({ "uploadId": mixed_upload, "format": "fvoci", "skipDuplicates": true }),
    )
    .await;
    assert_eq!(mixed_commit["summary"]["imported"]["boards"], 1);
    assert_eq!(
        mixed_commit["createdContainers"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        mixed_commit["createdContainers"][0]["title"],
        "Brand New Board"
    );
    assert_eq!(
        mixed_commit["summary"]["skipped"].as_array().map(Vec::len),
        Some(1)
    );
    let all_containers: Vec<Container> = ts
        .client
        .get(&format!("{TEST_WS}/containers"))
        .await
        .ok_json();
    let existing_count = all_containers
        .iter()
        .filter(|c| c.title == existing_title)
        .count();
    assert_eq!(
        existing_count, 1,
        "existing board must not be duplicated during partial-duplicate fvoci commit"
    );

    // 3) Archive containing a diary is refused upfront by inspect on a shared org workspace.
    let diary_line = json!({
        "type": "container",
        "data": {
            "id": new_id(),
            "workspaceId": TEST_WORKSPACE_ID,
            "kind": "diary",
            "title": "My Private Diary",
            "visibility": "private",
            "minimumRole": "editor",
        }
    });
    let diary_zip = build_zip(&[
        ("version.json", version),
        ("d1/container.jsonl", format!("{diary_line}\n").as_bytes()),
    ]);
    let diary_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "diary.fvoci", &diary_zip).await;
    let diary_inspect = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/inspect"),
            &json!({ "uploadId": diary_upload }),
        )
        .await;
    assert_eq!(diary_inspect.status.as_u16(), 400);
    ts.teardown().await;
}

#[tokio::test]
async fn blue_team_regressions_throttling_toctou_extensions_atomicity_guests_and_missing_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let alice_me = ts.add_user("alice_bt").await.me().await;
    let guest_id = ts.stranger().await;
    ts.app
        .store()
        .add_workspace_member(TEST_WORKSPACE_ID, &guest_id, WorkspaceRole::Guest)
        .await
        .expect("add guest");

    // 1) Inspect concurrency slot (429) on both uploadId and multipart when an import slot is held.
    let trello_json = sample_trello_export();
    let upload_slot = upload_tus_import(
        &ts.client,
        TEST_WORKSPACE_ID,
        "trello-export.txt",
        &trello_json,
    )
    .await;
    {
        let _held = ts.app.start_import(&importer_id).expect("hold slot");
        let busy_json = ts
            .client
            .post(
                &format!("{TEST_WS}/migrations/inspect"),
                &json!({ "uploadId": upload_slot }),
            )
            .await;
        assert_eq!(busy_json.status.as_u16(), 429);
        let busy_mp = Client::send(
            ts.client
                .request(Method::POST, &format!("{TEST_WS}/migrations/inspect"))
                .multipart(
                    Form::new().part("file", Part::bytes(trello_json.clone()).file_name("a.json")),
                ),
        )
        .await;
        assert_eq!(busy_mp.status.as_u16(), 429);
    }

    // 2) Extension-mismatch consistency (trello-export.txt) + availableMembers excludes Guests.
    let inspected_txt = inspect_upload(&ts.client, &upload_slot).await;
    assert_eq!(inspected_txt["detectedFormat"], "trello");
    let available = inspected_txt["availableMembers"]
        .as_array()
        .expect("availableMembers");
    assert!(available.iter().any(|m| m["id"] == alice_me.id));
    assert!(!available.iter().any(|m| m["id"] == guest_id));
    let commit_txt = commit_upload(
        &ts.client,
        &json!({ "uploadId": upload_slot, "format": "trello" }),
    )
    .await;
    assert_eq!(commit_txt["summary"]["format"], "trello");
    assert_eq!(commit_txt["summary"]["imported"]["boards"], 1);

    // 3) Obsidian ZIP named `vault.fvoci` sniffs and commits consistently without double-open error.
    let obs_zip = build_zip(&[("Notes.md", b"# Vault\n")]);
    let obs_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "vault.fvoci", &obs_zip).await;
    assert_eq!(
        inspect_upload(&ts.client, &obs_upload).await["detectedFormat"],
        "obsidian"
    );
    let obs_commit = commit_upload(&ts.client, &json!({ "uploadId": obs_upload })).await;
    assert_eq!(obs_commit["summary"]["format"], "obsidian");

    // 4) Missing staged archive file during inspect returns 404 (not 500).
    let vanished_upload =
        upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "vanished.json", &trello_json).await;
    std::fs::remove_file(
        ts.config
            .tmp_dir()
            .join("tus-imports")
            .join(format!("{vanished_upload}.archive")),
    )
    .expect("remove staged file");
    let vanished_res = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/inspect"),
            &json!({ "uploadId": vanished_upload }),
        )
        .await;
    assert_eq!(vanished_res.status.as_u16(), 404);

    assert_csv_dup_and_atomic_doc(&ts).await;
    assert_toctou_refuses_bad_authors(&ts, &importer_id, &guest_id).await;
    assert_pending_deletion_member_excluded(&ts, &alice_me.id).await;
    ts.teardown().await;
}

async fn assert_csv_dup_and_atomic_doc(ts: &crate::common::TestServer) {
    // 5) Long-stem (210-char) CSV duplicate detection matches board_title_of truncation cleanly.
    let long_name = format!("{}.csv", "a".repeat(210));
    let csv = b"Title,Status\nItem 1,Todo\n";
    let initial_upload = upload_tus_import(&ts.client, TEST_WORKSPACE_ID, &long_name, csv).await;
    let initial_commit = commit_upload(&ts.client, &json!({ "uploadId": initial_upload })).await;
    assert_eq!(
        initial_commit["summary"]["imported"]["boards"], 1,
        "initial long-stem CSV commit must create 1 board"
    );
    let dup_upload = upload_tus_import(&ts.client, TEST_WORKSPACE_ID, &long_name, csv).await;
    let dup_commit = commit_upload(
        &ts.client,
        &json!({ "uploadId": dup_upload, "skipDuplicates": true }),
    )
    .await;
    assert_eq!(
        dup_commit["createdContainers"],
        json!([]),
        "duplicate long-stem CSV must create zero containers"
    );
    assert_eq!(
        dup_commit["summary"]["format"], "spreadsheet",
        "skipped spreadsheet summary must report spreadsheet format"
    );
    assert_eq!(
        dup_commit["summary"]["skipped"].as_array().map(Vec::len),
        Some(1),
        "duplicate long-stem CSV must record 1 skipped board"
    );

    // 6) Atomic commit_document: corrupt `.docx` fails with 422 and leaves ZERO orphan empty Wikis.
    let before_wikis: Vec<Container> = ts
        .client
        .get(&format!("{TEST_WS}/containers"))
        .await
        .ok_json();
    let bad_doc_upload = upload_tus_import(
        &ts.client,
        TEST_WORKSPACE_ID,
        "broken.docx",
        b"PK\x03\x04not-a-valid-docx-archive",
    )
    .await;
    let bad_doc_res = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/commit"),
            &json!({ "uploadId": bad_doc_upload, "format": "document" }),
        )
        .await;
    assert_eq!(
        bad_doc_res.status.as_u16(),
        422,
        "corrupt docx commit must fail with 422"
    );
    let after_wikis: Vec<Container> = ts
        .client
        .get(&format!("{TEST_WS}/containers"))
        .await
        .ok_json();
    assert_eq!(
        after_wikis.len(),
        before_wikis.len(),
        "failed commit_document must never leave an orphan empty Wiki"
    );
}

async fn assert_toctou_refuses_bad_authors(
    ts: &crate::common::TestServer,
    importer_id: &str,
    guest_id: &str,
) {
    // 7) In-transaction TOCTOU enforcement in Store::create_containers(preserving_block_creators):
    // guest or non-member block.created_by is rejected atomically with StoreError::Refused (400).
    for bad_author in [guest_id.to_owned(), new_id()] {
        let cid = new_id();
        let mut cab = ContainersAndBlocks {
            containers: vec![Container {
                id: cid.clone(),
                workspace_id: TEST_WORKSPACE_ID.to_owned(),
                kind: ContainerKind::Board,
                title: "TOCTOU Guard Board".to_owned(),
                visibility: ContainerVisibility::Private,
                ..Container::default()
            }],
            blocks: vec![Block {
                id: new_id(),
                container_id: cid.clone(),
                block_type: BlockType::Card,
                title: "Spoofed Card".to_owned(),
                created_by: bad_author,
                ..Block::default()
            }],
        };
        let err = ts
            .app
            .store()
            .create_containers(
                NewContainers::whole(&mut cab).preserving_block_creators(),
                importer_id,
            )
            .await
            .map_err(StoreError::from)
            .expect_err("guest or non-member block creator must be rejected inside transaction");
        assert!(
            matches!(err, StoreError::Refused(_)),
            "expected StoreError::Refused, got {err:?}"
        );
        assert!(
            ts.app.store().get_container(&cid).await.is_err(),
            "rejected transaction must leave zero containers persisted"
        );
    }
}

async fn assert_pending_deletion_member_excluded(ts: &crate::common::TestServer, pending_id: &str) {
    // 8) Pending-deletion member (`users.deleted_at IS NOT NULL`) is excluded from inspect
    // availableMembers/suggestedMemberId and rejected pre-claim with 400 without consuming upload.
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = NOW() WHERE id = '{pending_id}'"
        ))
        .await
        .expect("mark member pending deletion");
    let zip = build_zip(&[(
        "Team 0123456789abcdef0123456789abcdef/Doc 11111111222222223333333344444444.md",
        b"---\nauthor: alice_bt\n---\n# Pending Deletion Check\n",
    )]);
    let upload_id = upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "pending.zip", &zip).await;
    let inspected = inspect_upload(&ts.client, &upload_id).await;
    assert!(
        !inspected["availableMembers"]
            .as_array()
            .expect("availableMembers")
            .iter()
            .any(|m| m["id"] == pending_id),
        "pending-deletion user must not appear in availableMembers"
    );
    let authors = inspected["detectedAuthors"]
        .as_array()
        .expect("detectedAuthors");
    assert_eq!(authors.len(), 1, "expected 1 detected author");
    assert!(
        authors[0]["suggestedMemberId"].is_null(),
        "pending-deletion user must not be auto-suggested"
    );
    let key = authors[0]["externalKey"].as_str().expect("externalKey");
    let rejected = ts
        .client
        .post(
            &format!("{TEST_WS}/migrations/commit"),
            &json!({ "uploadId": upload_id, "authorMap": { key: pending_id } }),
        )
        .await;
    assert_eq!(
        rejected.status.as_u16(),
        400,
        "commit with pending-deletion authorMap target must return 400 pre-claim"
    );
    let re_inspected = inspect_upload(&ts.client, &upload_id).await;
    assert_eq!(
        re_inspected["detectedFormat"], "notion",
        "pre-claim 400 must preserve the staged TUS upload for retry"
    );
}

/// A multipart inspection that declares no length is cut off at the file's limit and the
/// form's allowance: parts each within their own bounds and a file at its limit are not
/// read past the allowance.
#[tokio::test]
async fn a_chunked_multipart_inspection_is_cut_off_at_its_limit() {
    const CHUNK: usize = 64 * 1024;
    let ts = Setup::native().start().await.init_basic().await;
    let note = format!(
        "--cut\r\nContent-Disposition: form-data; name=\"note\"\r\nX: {}\r\n\r\n{}\r\n",
        "p".repeat(15 * 1024),
        "n".repeat(4000)
    );
    let file_head =
        "--cut\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.json\"\r\n\r\n";
    let piece = bytes::Bytes::from(vec![b'a'; CHUNK]);
    // Seven notes, each header under the 16 KiB of a part's headers and each value under
    // the 4 KiB of a field (136 KiB together), then a file of 64 MiB, its limit: past the
    // allowance of 128 KiB, which only the route's cap on the body sees, within the file.
    let chunks = std::iter::repeat_n(bytes::Bytes::from(note), 7)
        .chain(std::iter::once(bytes::Bytes::from(file_head)))
        .chain(std::iter::repeat_n(piece, 1024))
        .map(Ok::<_, std::io::Error>);
    let response = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/migrations/inspect"))
            .header("Content-Type", "multipart/form-data; boundary=cut")
            .body(reqwest::Body::wrap_stream(futures_util::stream::iter(
                chunks,
            ))),
    )
    .await;
    assert_eq!(response.status.as_u16(), 413, "{}", response.text());
    assert_eq!(response.error_reason(), "file_too_large");
    ts.teardown().await;
}

/// A native archive's authors are the members of its boards and whoever made its blocks:
/// one who left the board is in no member line, and is still one to map.
#[tokio::test]
async fn a_native_archive_names_the_makers_of_its_blocks_among_its_authors() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let card = crate::cards::new_block(&board.id, "", BlockType::Card);
    crate::boards::insert_block(&ts, card, &importer_id).await;
    let exported = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/archive/export", board.id))
        .await
        .body;
    let mut archive = zip::ZipArchive::new(Cursor::new(exported)).expect("an archive");
    let (made_by, left) = (format!("\"createdBy\":\"{importer_id}\""), new_id());
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("an entry");
        let name = entry.name().expect("an entry's name").into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("read the entry");
        if name.ends_with("/container.jsonl") {
            let text = String::from_utf8(bytes).expect("JSON lines");
            bytes = text
                .replace(&made_by, &format!("\"createdBy\":\"{left}\""))
                .into_bytes();
        }
        entries.push((name, bytes));
    }
    let entries: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let upload = upload_tus_import(
        &ts.client,
        TEST_WORKSPACE_ID,
        "left.fvoci",
        &build_zip(&entries),
    )
    .await;
    let inspected = inspect_upload(&ts.client, &upload).await;
    let keys: Vec<&str> = inspected["detectedAuthors"]
        .as_array()
        .expect("authors")
        .iter()
        .filter_map(|author| author["externalKey"].as_str())
        .collect();
    assert!(keys.contains(&left.as_str()), "{keys:?}");
    ts.teardown().await;
}

#[tokio::test]
async fn spreadsheet_migration_warnings_carry_structured_spreadsheet_warning() {
    use std::fmt::Write as _;

    let ts = Setup::native().start().await.init_basic().await;
    let long_title = "t".repeat(fvoci_model::BLOCK_TITLE_MAX_CHARS + 5);
    let mut csv = String::from("Title,,Score\n");
    for row in 0..105 {
        writeln!(csv, "{long_title},note {row},{row}").expect("writing CSV to String cannot fail");
    }
    let upload = upload_tus_import(&ts.client, TEST_WORKSPACE_ID, "warn.csv", csv.as_bytes()).await;
    let inspected = inspect_upload(&ts.client, &upload).await;
    let preview_warnings = inspected["warnings"].as_array().expect("preview warnings");
    assert_eq!(preview_warnings[0]["code"], "csv_row_warning");
    assert_eq!(preview_warnings[0]["reason"], "");
    assert_eq!(
        preview_warnings[0]["spreadsheetWarning"],
        json!({"code": "headerMissing", "row": 1, "column": 1, "name": "B"})
    );

    let committed = commit_upload(&ts.client, &json!({ "uploadId": upload })).await;
    let warnings = committed["summary"]["warnings"]
        .as_array()
        .expect("commit warnings");
    assert_eq!(warnings[0]["code"], "csv_row_warning");
    assert_eq!(warnings[0]["reason"], "");
    assert_eq!(
        warnings[0]["spreadsheetWarning"],
        json!({"code": "headerMissing", "row": 1, "column": 1, "name": "B"})
    );
    let more = warnings.last().expect("overflow more entry");
    assert_eq!(more["code"], "csv_row_warning");
    assert_eq!(more["spreadsheetWarning"]["code"], "more");
    assert_eq!(more["spreadsheetWarning"]["count"], 6);
    ts.teardown().await;
}
