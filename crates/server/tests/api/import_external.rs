//! External import (Trello JSON & Notion Markdown/CSV ZIP) integration & security tests.
use std::collections::HashSet;
use std::io::{Cursor, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ErrorKind::{BadRequest, NotFound, PayloadTooLarge};
use ImportFormat::{Notion, Trello};
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, PAGE_ORDER_FIELD, PageNode, WorkspaceRole, new_id,
};
use fvoci_server::app::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode as Code, TusCreateRequest,
};
use fvoci_server::error::{AppError, ErrorKind};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use zip::CompressionMethod::{Deflated, Stored};
use zip::write::SimpleFileOptions;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::export::put_part;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-import-api-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create integration test temp dir");
        Self(path)
    }

    /// The file of the directory by `name`, written with `bytes`.
    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("write the fixture");
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Spawns a local loopback TCP listener that counts every incoming connection to prove
/// external URLs in Trello/Notion imports never trigger outbound network requests (SSRF).
async fn spawn_ssrf_trap() -> (SocketAddr, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await;
    let listener = listener.expect("bind loopback SSRF trap");
    let addr = listener.local_addr().expect("trap local addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    let task = tokio::spawn(async move {
        while let Ok((_stream, _peer)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    (addr, hits, task)
}

/// Builds a ZIP archive in memory from `(entry_name, content)` tuples, all packed by
/// `method`.
fn zip_of(method: zip::CompressionMethod, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(method);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        writer.start_file(*name, options).expect("start zip entry");
        writer.write_all(content).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// Imports the file at `path` into the workspace, as the user, that `into` names: under
/// `limits` if any are given, and under those of the organization's largest file if not.
async fn import(
    ts: &TestServer,
    path: &Path,
    format: ImportFormat,
    (workspace, user): (&str, &str),
    limits: Option<BundleLimits>,
) -> Result<ImportSummary, AppError> {
    let app = &ts.app;
    let Some(limits) = limits else {
        return app
            .import_external_archive(path, format, workspace, user)
            .await;
    };
    app.import_external_archive_with_limits(path, format, workspace, user, limits)
        .await
}

/// The kind of the error that refuses that import, if one does.
async fn refusal(
    ts: &TestServer,
    path: &Path,
    format: ImportFormat,
    into: (&str, &str),
    limits: Option<BundleLimits>,
) -> Option<ErrorKind> {
    let done = import(ts, path, format, into, limits).await;
    done.err().map(|error| error.kind())
}

/// The default limits, changed by `change`.
fn limits(change: impl FnOnce(&mut BundleLimits)) -> BundleLimits {
    let mut limits = BundleLimits::default();
    change(&mut limits);
    limits
}

/// Recursively counts files stored under the server's local file storage root, ignoring `.tmp`.
fn count_stored_files(root: &Path) -> usize {
    fn walk(dir: &Path) -> usize {
        let Ok(read) = std::fs::read_dir(dir) else {
            return 0;
        };
        let mut total = 0;
        for entry in read.flatten() {
            if entry.file_name() == ".tmp" {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                total += walk(&path);
            } else if path.is_file() {
                total += 1;
            }
        }
        total
    }
    walk(root)
}

/// Asserts that `TEST_WORKSPACE_ID` has zero boards, zero wikis, and zero files in storage.
async fn assert_nothing_stored(ts: &TestServer, context: &str) {
    let boards: Vec<Container> = ts.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    let stored_files = count_stored_files(Path::new(&ts.app.config().file_storage_path));
    let (boards, wikis) = (boards.len(), wikis.len());
    assert_eq!(boards, 0, "{context}: expected 0 boards, found {boards}");
    assert_eq!(wikis, 0, "{context}: expected 0 wikis, found {wikis}");
    assert_eq!(stored_files, 0, "{context}: expected 0 stored files");
}

/// The nodes of the type in the document, in its order.
fn nodes<'a>(value: &'a Value, node_type: &str) -> Vec<&'a Value> {
    fn find<'a>(value: &'a Value, node_type: &str, out: &mut Vec<&'a Value>) {
        if let Some(obj) = value.as_object() {
            if obj.get("type").and_then(Value::as_str) == Some(node_type) {
                out.push(value);
            }
            if let Some(Value::Array(children)) = obj.get("content") {
                for child in children {
                    find(child, node_type, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    find(value, node_type, &mut out);
    out
}

/// The bytes of the file that the node of a body names, downloaded from the container.
async fn file_of(ts: &TestServer, container: &str, node: &Value) -> Vec<u8> {
    let id = node["attrs"]["fileId"].as_str().expect("fileId");
    let path = format!("{TEST_WS}/containers/{container}/files/{id}");
    let downloaded = ts.client.get(&path).await;
    downloaded.check_ok();
    downloaded.body
}

fn build_trello_fixture(trap_img_url: &str, trap_att_url: &str) -> String {
    let trello_json = json!({
        "id": "board-trello-1",
        "name": "Product Launch",
        "desc": "Quarterly release checklist and tasks.",
        "lists": [
            {"id": "list-todo", "name": "To Do", "closed": false, "pos": 100.0},
            {"id": "list-done", "name": "Done", "closed": false, "pos": 200.0},
            {"id": "list-arch", "name": "Old Archive", "closed": true, "pos": 300.0}
        ],
        "labels": [
            {"id": "lbl-bug", "name": "Bug", "color": "red"},
            {"id": "lbl-green", "name": "", "color": "green"}
        ],
        "cards": [
            {
                "id": "card-1",
                "name": "Ship v1 release",
                "desc": "## Notes\n\nShip **carefully**.\n\n![Banner](TRAP_IMG)\n\n| Area | Owner |\n| --- | --- |\n| API | Ready |",
                "idList": "list-todo",
                "idLabels": ["lbl-bug", "lbl-green"],
                "start": "2026-06-01T00:00:00.000Z",
                "due": "2026-06-15T12:00:00.000Z",
                "pos": 10.0,
                "closed": false,
                "idChecklists": ["chk-1"],
                "attachments": [
                    {"id": "att-1", "name": "Secret Spec", "url": trap_att_url},
                    {"id": "att-2", "name": "Public Docs", "url": "https://example.com/docs"}
                ]
            },
            {"id": "card-2", "name": "Prepare announcement", "desc": "Draft blog post.",
             "idList": "list-done", "idLabels": [], "pos": 20.0, "closed": false},
            {"id": "card-closed", "name": "Closed card", "idList": "list-todo", "closed": true},
            {"id": "card-in-closed-list", "name": "Card in archived list", "idList": "list-arch", "closed": false}
        ],
        "checklists": [{
            "id": "chk-1",
            "name": "Pre-flight",
            "idCard": "card-1",
            "pos": 1.0,
            "checkItems": [
                {"id": "ci-1", "name": "Run migrations", "state": "complete", "pos": 1.0},
                {"id": "ci-2", "name": "Tag release", "state": "incomplete", "pos": 2.0}
            ]
        }],
        "actions": [
            {"id": "act-1", "type": "commentCard", "date": "2026-06-02T08:30:00.000Z",
             "data": {"text": "Looks **good** to ship.", "card": {"id": "card-1"}},
             "memberCreator": {"fullName": "Contributor A", "username": "contrib_a"}},
            {"id": "act-2", "type": "commentCard", "date": "2026-06-03T09:00:00.000Z",
             "data": {"text": "Verified staging.", "card": {"id": "card-1"}},
             "memberCreator": {"fullName": "", "username": "reviewer_b"}},
            {"id": "act-3", "type": "commentCard", "date": "2026-06-03T10:00:00.000Z",
             "data": {"text": "Comment on closed card", "card": {"id": "card-closed"}},
             "memberCreator": {"fullName": "Contributor A"}},
            {"id": "act-4", "type": "updateCard", "date": "2026-06-03T11:00:00.000Z",
             "data": {"card": {"id": "card-1"}}}
        ]
    });
    trello_json.to_string().replace("TRAP_IMG", trap_img_url)
}

async fn assert_trello_board_properties(ts: &TestServer) -> Container {
    let boards: Vec<Container> = ts.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    assert_eq!(boards.len(), 1, "one board visible via API");
    let board = boards.into_iter().next().expect("board present");
    assert_eq!(board.kind, ContainerKind::Board, "container is Board");
    assert_eq!(board.title, "Product Launch", "board title preserved");
    let description = "Quarterly release checklist and tasks.";
    assert_eq!(board.description, description, "description preserved");
    let kinds = board.card_properties.iter();
    let kinds = kinds.map(|prop| (prop.name.as_str(), prop.property_type.as_str()));
    let expected = [
        ("Status", "select"),
        ("Labels", "multiSelect"),
        ("Due", "date"),
    ];
    let kinds: Vec<(&str, &str)> = kinds.collect();
    assert_eq!(kinds, expected, "properties for lists, labels and dates");
    let status_opts = &board.card_properties[0].options;
    assert_eq!(
        status_opts.len(),
        2,
        "closed list excluded from status options"
    );
    board
}

async fn assert_trello_cards_and_comments(
    ts: &TestServer,
    board: &Container,
    importer_id: &str,
    trap_att_url: &str,
) {
    let blocks = crate::blocks::blocks_of(&ts.client, &board.id).await;
    let ships = |b: &&Block| b.block_type == BlockType::Card && b.title == "Ship v1 release";
    let ship_card = blocks.iter().find(ships);
    let ship_card = ship_card.expect("Ship v1 release card stored");
    let due_id = board.card_properties[2].id.as_str();
    let due = &ship_card.fields["properties"][due_id];
    assert_eq!(due["from"], "2026-06-01", "start date stored on card");
    assert_eq!(due["to"], "2026-06-15", "due date stored on card");

    let card_body = &ship_card.body.as_ref().expect("card has body").document().0;
    let task_items = nodes(card_body, "taskItem");
    assert_eq!(task_items.len(), 2, "checklist items converted to taskItem");
    assert_eq!(
        task_items[0]["attrs"]["checked"], true,
        "first item complete"
    );
    assert_eq!(task_items[1]["attrs"]["checked"], false, "second item open");
    let tables = nodes(card_body, "table");
    assert_eq!(tables.len(), 1, "Markdown table inside card preserved");
    let body_text = serde_json::to_string(card_body).expect("serialize card body");
    let linked = body_text.contains("https://example.com/docs") && body_text.contains(trap_att_url);
    assert!(linked, "external attachment URLs kept as links in body");
    let fetched =
        body_text.contains("\"type\":\"file\"") || body_text.contains("\"type\":\"image\"");
    assert!(
        !fetched,
        "no file or image blocks fetched from external URLs"
    );

    let is_comment = |b: &&Block| b.block_type == BlockType::Comment;
    let comments: Vec<&Block> = blocks.iter().filter(is_comment).collect();
    assert_eq!(comments.len(), 2, "two comments stored on card");
    for comment in &comments {
        assert_eq!(comment.parent_id, ship_card.id, "comment parent is card");
        assert_eq!(comment.created_by, importer_id, "created_by is importer");
        assert_eq!(comment.modified_by, importer_id, "modified_by is importer");
    }
    let text = |comment: &&Block| {
        let body = comment.body.as_ref().expect("comment body");
        serde_json::to_string(body.document()).expect("json")
    };
    let comment_texts: Vec<String> = comments.iter().map(text).collect();
    let says = |who: &str| comment_texts.iter().any(|t| t.contains(who));
    let full_name = says("가져옴: Contributor A");
    assert!(full_name, "fullName preserved as text attribution");
    let username = says("가져옴: reviewer_b");
    assert!(username, "username fallback preserved as text attribution");
}

#[tokio::test]
async fn trello_json_round_trip_imports_board_properties_checklists_comments_and_blocks_ssrf() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let (trap_addr, trap_hits, trap_task) = spawn_ssrf_trap().await;
    let trap_img_url = format!("http://{trap_addr}/ssrf-image.png");
    let trap_att_url = format!("http://{trap_addr}/ssrf-secret.pdf");
    let tmp = TestDir::new();
    let fixture = build_trello_fixture(&trap_img_url, &trap_att_url);
    let json_path = tmp.file("trello.json", fixture);
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let summary = import(&ts, &json_path, Trello, into, None).await;
    let summary = summary.expect("Trello import succeeds");

    assert_eq!(summary.format, Trello, "summary format");
    assert_eq!(summary.imported.boards, 1, "one board imported");
    assert_eq!(summary.imported.wikis, 0, "zero wikis imported");
    assert_eq!(summary.imported.cards, 2, "two open cards imported");
    assert_eq!(summary.imported.comments, 2, "two comments imported");
    assert_eq!(summary.imported.files, 0, "no remote files fetched");
    assert_eq!(summary.container_ids.len(), 1, "one container ID returned");
    let hits = trap_hits.load(Ordering::SeqCst);
    assert_eq!(hits, 0, "SSRF trap must receive zero connections");
    let skipped = summary.skipped.iter();
    let closed = skipped
        .filter(|w| w.code == Code::ClosedItemSkipped)
        .count();
    // The closed list, the closed card, and the card in the closed list.
    assert!(closed >= 3, "what is closed is reported as skipped");
    let warned = |code: Code| summary.warnings.iter().any(|w| w.code == code);
    let attachment = warned(Code::ExternalAttachmentLinked);
    assert!(attachment, "external attachments recorded as warnings");
    let image = warned(Code::ExternalImageLinked);
    assert!(image, "external image recorded as warning");

    let board = assert_trello_board_properties(&ts).await;
    assert_trello_cards_and_comments(&ts, &board, &importer_id, &trap_att_url).await;
    trap_task.abort();
    ts.teardown().await;
}

struct NotionFixtureAssets {
    outer_zip: Vec<u8>,
    png_bytes: &'static [u8],
    pdf_bytes: &'static [u8],
    txt_bytes: &'static [u8],
}

/// The page and the database of the Notion export, and what lies under them, by the
/// names Notion gives them.
const HANDBOOK: &str = "Workspace Export/Handbook 0123456789abcdef0123456789abcdef";
const ROADMAP: &str = "Workspace Export/Roadmap 11111111111111111111111111111111";

fn build_notion_fixture(trap_img_url: &str) -> NotionFixtureAssets {
    let handbook_md = format!(
        "# Handbook\n\nWelcome to the guide.\n\n\
         | Service | Port |\n| --- | --- |\n| API | 8080 |\n| Worker | 9090 |\n\n\
         See [Architecture](Handbook%200123456789abcdef0123456789abcdef/Architecture%20fedcba9876543210fedcba9876543210.md).\n\n\
         ![Diagram](Handbook%200123456789abcdef0123456789abcdef/diagram.png)\n\n\
         [Spec PDF](Handbook%200123456789abcdef0123456789abcdef/spec.pdf)\n\n\
         ![Remote]({trap_img_url})\n\n\
         ![Missing](missing-local.png)\n"
    );
    let arch_md =
        b"# Architecture\n\n```rust\nfn main() {}\n```\n\n- [x] Designed\n- [ ] Reviewed\n";
    let deep_md = b"# Deep Guide\n\nNested under synthetic folder page.\n";
    let csv_short = b"Name,Status\nLaunch Checklist,In Progress\n";
    let csv_all = "\u{FEFF}Name,Status,Tags,Timeline,Done,Points,Link,Notes\n\
Launch Checklist,In Progress,\"Web, API\",2026-07-01 → 2026-07-10,Yes,13,https://example.com/launch,Track all rollout steps carefully.\n\
Security Audit,Done,Security,\"July 20, 2026\",No,$500,https://example.com/audit,Review threat model thoroughly.\n\
Docs Polish,In Progress,Docs,2026-07-25,Yes,5,https://example.com/docs,Update onboarding guide text.\n";
    let launch_md = b"# Launch Checklist\n\nVerify rollout.\n\n[Checklist File](checklist.txt)\n";

    let png_bytes: &'static [u8] = b"\x89PNG\r\n\x1a\nfake-png-payload";
    let pdf_bytes: &'static [u8] = b"%PDF-1.7\nfake-pdf-payload";
    let txt_bytes: &'static [u8] = b"step 1: verify\nstep 2: release\n";

    let architecture = format!("{HANDBOOK}/Architecture fedcba9876543210fedcba9876543210.md");
    let deep = "Workspace Export/Guides/Deep Guide aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md";
    let launch = format!("{ROADMAP}/Launch Checklist 22222222222222222222222222222222.md");
    let entries: [(&str, &[u8]); 9] = [
        (&format!("{HANDBOOK}.md"), handbook_md.as_bytes()),
        (&architecture, arch_md),
        (&format!("{HANDBOOK}/diagram.png"), png_bytes),
        (&format!("{HANDBOOK}/spec.pdf"), pdf_bytes),
        (deep, deep_md),
        (&format!("{ROADMAP}.csv"), csv_short),
        (&format!("{ROADMAP}_all.csv"), csv_all.as_bytes()),
        (&launch, launch_md),
        (&format!("{ROADMAP}/checklist.txt"), txt_bytes),
    ];
    let inner_zip = zip_of(Deflated, &entries);
    let outer_zip = zip_of(Deflated, &[("Export-nested-part1.zip", &inner_zip)]);
    NotionFixtureAssets {
        outer_zip,
        png_bytes,
        pdf_bytes,
        txt_bytes,
    }
}

async fn assert_notion_wiki_tree(ts: &TestServer) -> (Container, String, String) {
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    assert_eq!(wikis.len(), 1, "one wiki stored");
    let wiki = wikis.into_iter().next().expect("wiki present");
    let pages = format!("{TEST_WS}/wikis/{}/pages", wiki.id);
    let tree: Vec<PageNode> = ts.client.get(&pages).await.ok_json();
    assert_eq!(tree.len(), 4, "wiki tree has 4 pages");
    // The page of the title: `Guides` is the synthetic page of a folder.
    let page = |title: &str| tree.iter().find(|p| p.title == title).expect(title);
    let (handbook_node, arch_node) = (page("Handbook"), page("Architecture"));
    let (guides_node, deep_node) = (page("Guides"), page("Deep Guide"));
    let under_handbook = arch_node.parent_id == handbook_node.id;
    assert!(under_handbook, "Architecture nested under Handbook");
    let under_guides = deep_node.parent_id == guides_node.id;
    assert!(under_guides, "Deep Guide nested under Guides");
    let (handbook_id, arch_id) = (handbook_node.id.clone(), arch_node.id.clone());
    (wiki, handbook_id, arch_id)
}

async fn assert_notion_wiki_body_and_files(
    ts: &TestServer,
    wiki: &Container,
    handbook_id: &str,
    arch_id: &str,
    png_bytes: &[u8],
    pdf_bytes: &[u8],
) {
    let filter = fvoci_store::BlockFilter::container(&wiki.id);
    let wiki_blocks = ts.app.store().get_blocks(&filter).await;
    let wiki_blocks = wiki_blocks.expect("read wiki blocks");
    let pages = wiki_blocks.iter();
    for page in pages.filter(|b| b.block_type == BlockType::Page) {
        let order = page.fields[PAGE_ORDER_FIELD].as_str();
        let ordered = order.is_some_and(|s| !s.is_empty());
        assert!(ordered, "every wiki page carries a non-empty order key");
    }
    let page = format!("{TEST_WS}/wikis/{}/pages/{handbook_id}", wiki.id);
    let handbook_res = ts.client.get(&page).await;
    handbook_res.check_ok();
    let hb_body = &handbook_res.value()["body"];

    let tables = nodes(hb_body, "table");
    assert_eq!(tables.len(), 1, "Handbook contains B1 table node");
    let headers = nodes(hb_body, "tableHeader");
    assert_eq!(headers.len(), 2, "table has 2 header cells");
    let cells = nodes(hb_body, "tableCell");
    assert_eq!(cells.len(), 4, "table has 4 body cells");

    let refs = nodes(hb_body, "reference");
    assert_eq!(refs.len(), 1, "internal link converted to reference node");
    let referred = &refs[0]["attrs"]["id"];
    assert_eq!(
        *referred, arch_id,
        "it points to the remapped Architecture page"
    );

    let imgs = nodes(hb_body, "image");
    assert_eq!(imgs.len(), 1, "only local image emitted as image block");
    let downloaded_png = file_of(ts, &wiki.id, imgs[0]).await;
    assert_eq!(downloaded_png, png_bytes, "local PNG round-tripped");

    let files = nodes(hb_body, "file");
    assert_eq!(files.len(), 1, "local PDF emitted as file block");
    let downloaded_pdf = file_of(ts, &wiki.id, files[0]).await;
    assert_eq!(downloaded_pdf, pdf_bytes, "local PDF round-tripped");
}

async fn assert_notion_board(ts: &TestServer, txt_bytes: &[u8]) {
    let boards: Vec<Container> = ts.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    assert_eq!(boards.len(), 1, "one board imported from CSV database");
    let board = &boards[0];
    assert_eq!(
        board.title, "Roadmap",
        "Notion ID suffix stripped from title"
    );
    let kinds = board.card_properties.iter();
    let inferred: HashSet<&str> = kinds.map(|p| p.property_type.as_str()).collect();
    let kinds = [
        "select",
        "multiSelect",
        "date",
        "checkbox",
        "number",
        "url",
        "text",
    ];
    for expected in kinds {
        let found = inferred.contains(expected);
        assert!(found, "CSV board inferred property type {expected}");
    }

    let board_blocks = crate::blocks::blocks_of(&ts.client, &board.id).await;
    let launch = |b: &&Block| b.block_type == BlockType::Card && b.title == "Launch Checklist";
    let launch_card = board_blocks.iter().find(launch);
    let launch_card = launch_card.expect("Launch Checklist card imported");
    let card_body = launch_card.body.as_ref();
    let card_body = card_body.expect("companion row Markdown attached as card body");
    let card_body = card_body.document();
    let card_files = nodes(&card_body.0, "file");
    assert_eq!(card_files.len(), 1, "companion card local file attached");
    let downloaded_txt = file_of(ts, &board.id, card_files[0]).await;
    assert_eq!(
        downloaded_txt, txt_bytes,
        "companion card file round-tripped"
    );
}

#[tokio::test]
async fn notion_zip_round_trip_imports_wiki_tree_tables_assets_and_csv_board() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let (trap_addr, trap_hits, trap_task) = spawn_ssrf_trap().await;
    let trap_img_url = format!("http://{trap_addr}/notion-pixel.png");
    let fixture = build_notion_fixture(&trap_img_url);
    let tmp = TestDir::new();
    let zip_path = tmp.file("notion-export.zip", &fixture.outer_zip);
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let summary = import(&ts, &zip_path, Notion, into, None).await;
    let summary = summary.expect("Notion import succeeds");

    let hits = trap_hits.load(Ordering::SeqCst);
    assert_eq!(hits, 0, "SSRF trap must receive zero connections");
    assert_eq!(summary.format, Notion, "summary format");
    assert_eq!(summary.imported.wikis, 1, "one wiki created");
    assert_eq!(summary.imported.boards, 1, "one board created");
    // Handbook, Architecture, the synthetic Guides and Deep Guide.
    assert_eq!(summary.imported.pages, 4, "four pages");
    assert_eq!(
        summary.imported.cards, 3,
        "three CSV rows imported as cards"
    );
    // diagram.png, spec.pdf and checklist.txt.
    assert_eq!(summary.imported.files, 3, "three local files stored");
    let warned = |code: Code| summary.warnings.iter().any(|w| w.code == code);
    let image = warned(Code::ExternalImageLinked);
    assert!(image, "external image warning emitted");
    let missing = warned(Code::MissingLocalAsset);
    assert!(missing, "missing local asset warning emitted");
    let duplicate = warned(Code::UnsupportedEntrySkipped);
    assert!(duplicate, "duplicate non-_all CSV skipped with warning");

    let (wiki, handbook_id, arch_id) = assert_notion_wiki_tree(&ts).await;
    let (png, pdf) = (fixture.png_bytes, fixture.pdf_bytes);
    assert_notion_wiki_body_and_files(&ts, &wiki, &handbook_id, &arch_id, png, pdf).await;
    assert_notion_board(&ts, fixture.txt_bytes).await;

    trap_task.abort();
    ts.teardown().await;
}

#[tokio::test]
async fn adversarial_traversal_and_symlinks_leave_zero_state() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let tmp = TestDir::new();

    let traversal_cases = [
        ("dotdot", "../etc/passwd", b"root:x:0:0".as_slice()),
        ("abs", "/etc/passwd", b"root:x:0:0".as_slice()),
        ("nested_dotdot", "a/../../escape.md", b"# nope".as_slice()),
        ("backslash", "a\\b.md", b"# nope".as_slice()),
        ("drive", "C:/evil.md", b"# nope".as_slice()),
    ];
    for (name, entry_name, content) in traversal_cases {
        let archive = zip_of(Stored, &[(entry_name, content)]);
        let path = tmp.file(&format!("{name}.zip"), archive);
        let kind = refusal(&ts, &path, Notion, into, None).await;
        assert_eq!(kind, Some(BadRequest), "{name} rejected as 400");
    }

    let stored = SimpleFileOptions::default().compression_method(Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let linked = writer.add_symlink("link.md", "/etc/passwd", stored);
    linked.expect("add symlink");
    let archive = writer.finish().expect("finish").into_inner();
    let symlink_path = tmp.file("symlink.zip", archive);
    let kind = refusal(&ts, &symlink_path, Notion, into, None).await;
    assert_eq!(kind, Some(BadRequest), "symlink rejected as 400");

    assert_nothing_stored(&ts, "after traversal and symlink attempts").await;
    ts.teardown().await;
}

#[tokio::test]
async fn adversarial_zip_bombs_and_bounds_leave_zero_state() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let tmp = TestDir::new();

    let zeros = vec![0_u8; 4 * 1024 * 1024];
    let bomb_path = tmp.file("bomb.zip", zip_of(Deflated, &[("bomb.md", &zeros)]));
    let kind = refusal(&ts, &bomb_path, Notion, into, None).await;
    assert_eq!(kind, Some(PayloadTooLarge), "zip bomb rejected as 413");

    let payload = vec![b'x'; 2_000];
    let archive = zip_of(Stored, &[("a.md", &payload), ("b.md", &payload)]);
    let total_path = tmp.file("total.zip", archive);
    let bound = limits(|limits| limits.max_total_unpacked_bytes = 3_000);
    let kind = refusal(&ts, &total_path, Notion, into, Some(bound)).await;
    assert_eq!(kind, Some(PayloadTooLarge), "total unpacked is 413");

    let bound = limits(|limits| limits.max_entries = 1);
    let kind = refusal(&ts, &total_path, Notion, into, Some(bound)).await;
    assert_eq!(kind, Some(PayloadTooLarge), "entry count is 413");

    assert_nothing_stored(&ts, "after zip bomb and bound violations").await;
    ts.teardown().await;
}

#[tokio::test]
async fn adversarial_payload_limits_are_rejected_with_zero_stored_state() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let tmp = TestDir::new();

    let deep_md = format!("{}boom", "> ".repeat(60));
    let archive = zip_of(Stored, &[("page.md", deep_md.as_bytes())]);
    let deep_md_zip = tmp.file("deep-md.zip", archive);
    let kind = refusal(&ts, &deep_md_zip, Notion, into, None).await;
    assert_eq!(kind, Some(BadRequest), "deep markdown is 400");

    let huge = format!("{{\"name\":\"{}\"}}", "a".repeat(2_000));
    let huge_trello = tmp.file("huge-trello.json", huge);
    let bound = limits(|limits| limits.max_trello_json_bytes = 512);
    let kind = refusal(&ts, &huge_trello, Trello, into, Some(bound)).await;
    assert_eq!(kind, Some(PayloadTooLarge), "oversized Trello JSON is 413");

    let (open, close) = ("[".repeat(80), "]".repeat(80));
    let nested_json = format!("{{\"name\":\"Deep\",\"extra\":{open}{close}}}");
    let deep_trello = tmp.file("deep-trello.json", nested_json);
    let kind = refusal(&ts, &deep_trello, Trello, into, None).await;
    assert_eq!(kind, Some(BadRequest), "deeply nested JSON is 400");

    let archive = zip_of(Stored, &[("db.csv", b"Name,Col\nA,1\nB,2\nC,3\n")]);
    let big_csv_zip = tmp.file("big-csv.zip", archive);
    let bound = limits(|limits| limits.max_csv_rows = 2);
    let kind = refusal(&ts, &big_csv_zip, Notion, into, Some(bound)).await;
    assert_eq!(kind, Some(PayloadTooLarge), "oversized CSV is 413");

    assert_nothing_stored(&ts, "after adversarial JSON/Markdown/CSV payloads").await;
    ts.teardown().await;
}

#[tokio::test]
async fn mid_import_failure_permissions_and_upload_bridge_preserve_atomicity() {
    let setup = Setup::native().configure(|config| config.wiki.wiki_page_depth = 2);
    let ts = setup.start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let into = (TEST_WORKSPACE_ID, importer_id.as_str());
    let tmp = TestDir::new();

    // 1. Atomicity: a Notion bundle with a valid Board + local file AND a Wiki violating
    //    `wiki_page_depth = 2` (3 levels deep) must leave 0 boards, 0 wikis, and 0 files!
    let entries: [(&str, &[u8]); 4] = [
        ("Tasks.csv", b"Name,Status\nItem 1,Todo\n"),
        ("Tasks/Item 1.md", b"# Item 1\n\n[Doc](doc.txt)\n"),
        ("Tasks/doc.txt", b"should never remain in storage"),
        ("L1/L2/L3.md", b"# Too deep for wiki_page_depth=2"),
    ];
    let atomic_zip = tmp.file("atomic.zip", zip_of(Stored, &entries));
    let kind = refusal(&ts, &atomic_zip, Notion, into, None).await;
    assert_eq!(kind, Some(BadRequest), "wiki depth violation is 400");
    assert_nothing_stored(&ts, "after mid-import wiki depth failure").await;

    // 2. Permission boundaries: non-member, guest, and unknown workspace all get 404.
    let trello_bytes = br#"{"name":"Perm Check","lists":[{"id":"l1","name":"Todo"}],"cards":[{"id":"c1","name":"One","idList":"l1"}]}"#;
    let valid_trello = tmp.file("valid-trello.json", trello_bytes);

    let outsider_id = ts.stranger().await;
    let outsider = (TEST_WORKSPACE_ID, outsider_id.as_str());
    let kind = refusal(&ts, &valid_trello, Trello, outsider, None).await;
    assert_eq!(kind, Some(NotFound), "non-member gets 404");

    let store = ts.app.store();
    let guest = store.add_workspace_member(TEST_WORKSPACE_ID, &outsider_id, WorkspaceRole::Guest);
    guest.await.expect("add guest");
    let kind = refusal(&ts, &valid_trello, Trello, outsider, None).await;
    assert_eq!(kind, Some(NotFound), "guest gets 404");

    let unknown = (UNKNOWN_ID, importer_id.as_str());
    let kind = refusal(&ts, &valid_trello, Trello, unknown, None).await;
    assert_eq!(kind, Some(NotFound), "unknown workspace gets 404");
    assert_nothing_stored(&ts, "after permission boundary rejections").await;

    ts.teardown().await;
}

#[tokio::test]
async fn import_upload_with_format_imports_trello_and_cleans_up_temp_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer_id = ts.client.me().await.id;
    let trello_bytes = br#"{"name":"Upload Bridge","lists":[{"id":"l1","name":"Todo"}],"cards":[{"id":"c1","name":"One","idList":"l1"}]}"#;

    let request = TusCreateRequest {
        purpose: fvoci_model::UploadPurpose::Import,
        container_id: String::new(),
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        filename: fvoci_model::CleanFilename::parse("board.json").expect("name"),
        size: u64::try_from(trello_bytes.len()).expect("small size"),
        content_type: "application/json".to_owned(),
    };
    let upload = ts.app.create_tus_upload(&importer_id, request).await;
    let upload = upload.expect("open import upload");
    let part = put_part(&ts.client, TEST_WORKSPACE_ID, &upload.id, 1, trello_bytes).await;
    part.check_no_content();
    let imports_dir = ts.app.config().tmp_dir().join("tus-imports");
    let archive_path = imports_dir.join(format!("{}.archive", upload.id));
    let app = &ts.app;
    let summary = app.import_upload_with_format(&upload, &archive_path, Trello);
    let summary = summary.await.expect("import_upload_with_format succeeds");
    assert_eq!((summary.imported.boards, summary.imported.cards), (1, 1));
    let left = std::fs::read_dir(&imports_dir).map_or(0, Iterator::count);
    assert_eq!(left, 0);
    ts.teardown().await;
}
