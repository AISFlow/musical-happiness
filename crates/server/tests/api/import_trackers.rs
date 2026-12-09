//! Issue trackers' exports (Jira, Linear, GitHub Issues, Asana) imported as boards:
//! keys, statuses, parents, "is blocked by" relations that the Gantt view draws, and
//! comments named after their authors, stored with every identifier renewed; exports
//! past the limits or of other shapes refused with nothing stored; and the formats
//! over HTTP.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fvoci_model::{Block, BlockType, Container, new_id};
use fvoci_server::app::{ImportFormat, ImportSummary};
use fvoci_server::error::{AppError, ErrorKind};
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-tracker-api-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn import(
    ts: &TestServer,
    format: ImportFormat,
    name: &str,
    bytes: &[u8],
) -> Result<ImportSummary, AppError> {
    let dir = TestDir::new();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).expect("write export");
    let importer = ts.client.me().await.id;
    ts.app
        .import_external_archive(&path, format, TEST_WORKSPACE_ID, &importer)
        .await
}

async fn board_titled(ts: &TestServer, title: &str) -> (Container, Vec<Block>) {
    let boards: Vec<Container> = ts.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    let board = boards
        .into_iter()
        .find(|board| board.title == title)
        .unwrap_or_else(|| panic!("no board {title}"));
    let blocks = crate::blocks::blocks_of(&ts.client, &board.id).await;
    (board, blocks)
}

fn property_id(board: &Container, name: &str) -> String {
    board
        .card_properties
        .iter()
        .find(|property| property.name == name)
        .unwrap_or_else(|| panic!("no property {name}"))
        .id
        .clone()
}

fn card<'a>(blocks: &'a [Block], title: &str) -> &'a Block {
    blocks
        .iter()
        .find(|block| {
            block.block_type == BlockType::Card
                && (block.title == title || block.title.ends_with(&format!(" {title}")))
        })
        .unwrap_or_else(|| panic!("no card {title}"))
}

fn predecessors(card: &Block, relation: &str) -> Vec<String> {
    card.fields["properties"][relation]
        .as_array()
        .map_or_else(Vec::new, |links| {
            links
                .iter()
                .filter_map(|link| link["card"].as_str().map(str::to_owned))
                .collect()
        })
}

const JIRA_CSV: &str = "Summary,Issue key,Issue id,Issue Type,Status,Priority,Labels,Labels,Due date,Custom field (Start date),Parent,Inward issue link (Blocks),Comment,Project name\n\
Portal epic,DEV-100,1,Epic,To Do,High,,,,,,,,Developer Portal\n\
Build API,DEV-108,2,Story,In Progress,Medium,backend,api,15/Jun/24,03/Jun/24,DEV-100,,\"31/Mar/24 6:49 AM;bob;Looks *good*\",Developer Portal\n\
Ship UI,DEV-109,3,Story,To Do,Low,frontend,,20/Jun/24,16/Jun/24,DEV-100,DEV-108,,Developer Portal\n\
Loop A,DEV-110,4,Task,To Do,,,,22/Jun/24,21/Jun/24,,DEV-111,,Developer Portal\n\
Loop B,DEV-111,5,Task,To Do,,,,24/Jun/24,23/Jun/24,,DEV-110,,Developer Portal\n";

#[tokio::test]
async fn jira_csv_imports_a_board_with_keys_parents_relations_and_comments() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer = ts.client.me().await.id;
    let summary = import(&ts, ImportFormat::Jira, "jira.csv", JIRA_CSV.as_bytes())
        .await
        .expect("a Jira CSV is imported, its blocking loop broken");
    assert_eq!(summary.format, ImportFormat::Jira);
    assert_eq!(
        (
            summary.imported.boards,
            summary.imported.cards,
            summary.imported.comments
        ),
        (1, 5, 1)
    );

    let (board, blocks) = board_titled(&ts, "Developer Portal").await;
    let key = property_id(&board, "Issue Key");
    let relation = property_id(&board, "Blocked by");
    let epic = card(&blocks, "Portal epic");
    let api = card(&blocks, "Build API");
    let ui = card(&blocks, "Ship UI");
    assert_eq!(api.fields["properties"][&key], json!("DEV-108"));
    assert_eq!(
        api.title, "DEV-108 Build API",
        "the tracker's key leads the stored title, which search reads"
    );
    assert!(
        api.number.is_some_and(|number| number != 108),
        "the board numbers its cards anew: {:?}",
        api.number
    );
    assert_eq!(api.parent_id, epic.id, "the parent is the epic's card");
    assert_eq!(
        predecessors(ui, &relation),
        [api.id.as_str()],
        "renewed to the stored card"
    );
    let looped = predecessors(card(&blocks, "Loop A"), &relation).len()
        + predecessors(card(&blocks, "Loop B"), &relation).len();
    assert_eq!(looped, 1, "a loop of blocks keeps one arrow");
    let gantt = blocks
        .iter()
        .find(|block| {
            block.block_type == BlockType::View && block.fields["viewType"] == json!("gantt")
        })
        .expect("a Gantt view");
    assert_eq!(gantt.fields["dependencyPropertyId"], json!(relation));
    let comment = blocks
        .iter()
        .find(|block| block.block_type == BlockType::Comment)
        .expect("a comment");
    assert_eq!(
        (comment.parent_id.as_str(), comment.created_by.as_str()),
        (api.id.as_str(), importer.as_str())
    );
    let text = serde_json::to_string(&comment.body).expect("body");
    assert!(text.contains("가져옴: bob"), "{text}");
    ts.teardown().await;
}

#[tokio::test]
async fn linear_github_and_asana_exports_import_as_boards() {
    let ts = Setup::native().start().await.init_basic().await;
    let linear = json!({"data": {"issues": {"nodes": [
        {"identifier": "ENG-1", "title": "Blocker", "state": {"name": "Todo"}, "priorityLabel": "Urgent",
         "project": {"name": "Linear Roadmap"},
         "relations": {"nodes": [{"type": "blocks", "relatedIssue": {"identifier": "ENG-2"}}]}},
        {"identifier": "ENG-2", "title": "Blocked", "state": {"name": "Backlog"}, "parent": {"identifier": "ENG-1"}}
    ]}}});
    import(
        &ts,
        ImportFormat::Linear,
        "linear.json",
        linear.to_string().as_bytes(),
    )
    .await
    .expect("a Linear JSON is imported");
    let (board, blocks) = board_titled(&ts, "Linear Roadmap").await;
    let relation = property_id(&board, "Blocked by");
    let blocker = card(&blocks, "Blocker");
    assert_eq!(
        predecessors(card(&blocks, "Blocked"), &relation),
        [blocker.id.as_str()]
    );
    assert_eq!(card(&blocks, "Blocked").parent_id, blocker.id);

    let github = json!([
        {"number": 412, "title": "Crash", "state": "OPEN", "labels": [{"name": "bug"}],
         "url": "https://github.com/acme/app/issues/412",
         "comments": [{"author": {"login": "hubot"}, "body": "Repro?", "createdAt": "2024-09-01T00:00:00Z"}]},
        {"number": 413, "title": "Fix", "state": "CLOSED", "blockedBy": [412]}
    ]);
    let summary = import(
        &ts,
        ImportFormat::Github,
        "issues.json",
        github.to_string().as_bytes(),
    )
    .await
    .expect("GitHub issues are imported");
    assert_eq!((summary.imported.cards, summary.imported.comments), (2, 1));
    let (board, blocks) = board_titled(&ts, "acme/app").await;
    let key = property_id(&board, "Issue Key");
    assert_eq!(
        card(&blocks, "Crash").fields["properties"][&key],
        json!("#412")
    );

    let asana = "Task ID,Name,Section/Column,Completed At,Notes,Projects,Parent task,Blocked By (Dependencies)\n\
                 1,Design,Doing,,Sketch it,Website,,\n\
                 2,Mockups,Done,2024-01-05,,Website,Design,\n\
                 3,Build,To do,,,Website,,2\n";
    import(&ts, ImportFormat::Asana, "asana.csv", asana.as_bytes())
        .await
        .expect("an Asana CSV is imported");
    let (board, blocks) = board_titled(&ts, "Website").await;
    let relation = property_id(&board, "Blocked by");
    assert_eq!(
        card(&blocks, "Mockups").parent_id,
        card(&blocks, "Design").id
    );
    assert_eq!(
        predecessors(card(&blocks, "Build"), &relation),
        [card(&blocks, "Mockups").id.clone()]
    );
    ts.teardown().await;
}

#[tokio::test]
async fn exports_past_the_limits_or_of_other_shapes_store_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut rows = String::from("Summary,Issue key\n");
    for at in 0..=10_000 {
        let _ = writeln!(rows, "Issue {at},K-{at}");
    }
    let error = import(&ts, ImportFormat::Jira, "many.csv", rows.as_bytes())
        .await
        .expect_err("10,001 issues are refused");
    assert_eq!(error.kind(), ErrorKind::PayloadTooLarge, "{error}");

    let huge = vec![b' '; 64 * 1024 * 1024 + 1];
    let error = import(&ts, ImportFormat::Linear, "huge.json", &huge)
        .await
        .expect_err("an export past 64 MiB is refused");
    assert_eq!(error.kind(), ErrorKind::PayloadTooLarge, "{error}");

    for (format, name, text) in [
        (ImportFormat::Jira, "x.csv", "a,b\n1,2\n"),
        (ImportFormat::Github, "x.json", "{\"number\": 1"),
        (
            ImportFormat::Github,
            "x.json",
            "[{\"title\": \"no number\"}]",
        ),
        (ImportFormat::Asana, "x.json", "{\"data\": []}"),
        (ImportFormat::Linear, "x.csv", "\u{0}"),
    ] {
        let error = import(&ts, format, name, text.as_bytes())
            .await
            .expect_err(text);
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{text}: {error}");
    }
    let boards: Vec<Container> = ts.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    assert!(boards.is_empty(), "nothing is stored: {boards:?}");
    ts.teardown().await;
}

#[tokio::test]
async fn trackers_and_confluence_are_named_over_http() {
    let ts = Setup::native().start().await.init_basic().await;
    let upload = |name: &'static str, bytes: Vec<u8>| {
        let client = ts.client.clone();
        async move {
            crate::uploads::tus_upload_import(&client, TEST_WORKSPACE_ID, name, &bytes)
                .await
                .unwrap_or_else(|_| panic!("upload {name}"))
        }
    };
    let id = upload("jira.csv", JIRA_CSV.as_bytes().to_vec()).await;
    let res = ts
        .client
        .post(
            &format!("{TEST_WS}/archive/import"),
            &json!({"uploadId": id, "format": "jira"}),
        )
        .await;
    res.check_ok();
    assert_eq!(res.value()["format"], json!("jira"));
    assert_eq!(res.value()["imported"]["cards"], json!(5));

    let id = upload("issues.csv", b"number,title\n1,x\n".to_vec()).await;
    let res = ts
        .client
        .post(
            &format!("{TEST_WS}/archive/import"),
            &json!({"uploadId": id, "format": "github"}),
        )
        .await;
    res.check_bad_request();
    let detail = res.value()["detail"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        detail.contains(".json"),
        "GitHub Issues are read from JSON only: {detail}"
    );

    let id = upload("space.csv", b"a,b\n".to_vec()).await;
    let res = ts
        .client
        .post(
            &format!("{TEST_WS}/archive/import"),
            &json!({"uploadId": id, "format": "confluence"}),
        )
        .await;
    res.check_bad_request();
    let detail = res.value()["detail"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        detail.contains(".zip"),
        "a Confluence space is a .zip: {detail}"
    );
    ts.teardown().await;
}
