//! End-to-end API integration tests for pure-Rust attachment text extraction (`.hwp`,
//! `.hwpx`, `.docx`, `.doc`, and all attachment filenames), parent-document unified search
//! in the database, `[filename] …` snippets, version updates/restores, attachment
//! removal, and tenant/private/diary isolation; and a PDF the reader of PDFs could not
//! read now is left to be read again, not taken for one with no text.

use fvoci_model::ContainerVisibility::{self, Open, Private};
use fvoci_model::search::HitKind;
use fvoci_model::{Block, Card, Container, OrgKind, SearchHit, Unit, UserWorkspace};
use fvoci_server::collab::worker::WorkerCommand;
use fvoci_server::config::search::SearchSettings;
use fvoci_server::file_text::fixtures::{
    DocPiece, DocProtection, DocTable, build_doc, build_docx, build_hwp, build_simple_docx,
    build_simple_hwp, build_simple_hwpx, build_zip, hwp_para_text,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::boards::{duplicate_board, new_board};
use crate::card_attachments::attachments_of;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::{search, started};
use crate::export::import;
use crate::files::{upload, upload_in, uploaded_id};
use crate::search_pages::{new_page, new_wiki};
use crate::steps::Steps;
use crate::uploads::tus_upload_import;

const EMPTY_HITS: [SearchHit; 0] = [];

fn body_with_files(text: &str, file_ids: &[&str]) -> Value {
    let paragraph = json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let file = |file_id: &&str| json!({"type": "file", "attrs": {"fileId": file_id}});
    let mut content = vec![paragraph];
    content.extend(file_ids.iter().map(file));
    json!({"type": "doc", "content": content})
}

fn plain_body(text: &str) -> Value {
    body_with_files(text, &[])
}

fn joined_snippet(hit: &SearchHit) -> String {
    hit.snippet.iter().map(|p| p.text.as_str()).collect()
}

fn has_matched(hit: &SearchHit, needle: &str) -> bool {
    hit.snippet
        .iter()
        .any(|part| part.matched && part.text.eq_ignore_ascii_case(needle))
}

/// Whose hit it is, and of what kind.
fn of(hit: &SearchHit) -> (&str, HitKind) {
    (hit.id.as_str(), hit.kind)
}

/// A server whose search is asked as often as a test asks.
async fn unlimited() -> TestServer {
    let search = SearchSettings {
        search_requests_per_second: 0,
        ..SearchSettings::default()
    };
    let setup = Setup::native().search(search);
    setup.start().await.init_basic().await
}

/// What `query` finds in `ws` for the first user, once the index job analyzed the
/// files uploaded so far: their text is analyzed off the upload.
async fn hits(th: &TestServer, ws: &str, query: &str) -> Vec<SearchHit> {
    hits_as(th, &th.client, ws, query).await
}

/// What `query` finds in `ws` for `client`, once the index job ran.
async fn hits_as(th: &TestServer, client: &Client, ws: &str, query: &str) -> Vec<SearchHit> {
    fvoci_server::search::tend(&th.app).await;
    search(client, ws, query).await.ok_json()
}

/// How many hits `query` has in the test workspace for the first user.
async fn count(th: &TestServer, query: &str) -> usize {
    hits(th, TEST_WS, query).await.len()
}

/// The one hit of `query` in `ws` for the first user, whose snippet starts with `starts`.
async fn one_hit(th: &TestServer, ws: &str, query: &str, starts: &str) -> SearchHit {
    let mut found = hits(th, ws, query).await;
    assert_eq!(found.len(), 1, "{query}: one hit: {found:?}");
    let hit = found.remove(0);
    let snippet = joined_snippet(&hit);
    assert!(snippet.starts_with(starts), "{query}: {snippet:?}");
    hit
}

async fn upload_ok(client: &Client, container_id: &str, filename: &str, bytes: &[u8]) -> String {
    let res = upload(client, container_id, filename, bytes).await;
    res.check_created();
    uploaded_id(&res)
}

/// A board of the first user in the test workspace.
async fn board_of(th: &TestServer, visibility: ContainerVisibility, title: &str) -> Container {
    let board = new_board(TEST_WORKSPACE_ID, visibility, title);
    th.client.create_board(&board).await.created_json()
}

/// A card on the board whose body has the text and the files.
async fn card_of(th: &TestServer, board_id: &str, title: &str, text: &str, files: &[&str]) -> Card {
    let card = json!({"title": title, "body": body_with_files(text, files)});
    let cards = format!("{TEST_WS}/boards/{board_id}/cards");
    th.client.post(&cards, &card).await.created_json()
}

/// Writes the body of what is at `at`, read at `read_at`.
async fn write_body(th: &TestServer, at: &str, read_at: Value, body: Value) {
    let written = json!({"readAt": read_at, "body": body});
    th.client.patch(at, &written).await.check_ok();
}

/// Makes the uploaded file the version of `file` after its first.
async fn add_version(th: &TestServer, board_id: &str, file: &str, uploaded: &str) {
    let versions = format!("{TEST_WS}/containers/{board_id}/files/{file}/versions");
    let next = json!({"baseVersion": 1, "fileId": uploaded});
    th.client.post(&versions, &next).await.check_created();
}

async fn seed_board_card_attachments(th: &TestServer) -> String {
    let board = board_of(th, Open, "Docs Board").await;
    let deep_filler = "일반조항안내문 ".repeat(300);
    let contract_payload = build_simple_hwpx(&[&deep_filler, "제99조 심층특약키워드 확인"]);
    let contract_id = upload_ok(&th.client, &board.id, "계약서.hwpx", &contract_payload).await;
    let pdf_id = upload_ok(&th.client, &board.id, "연간예산안.pdf", b"%PDF-1.7\nbinary").await;
    let encrypted_hwp = build_hwp(1 << 1, &[&hwp_para_text("암호화비공개문구")]);
    let enc_id = upload_ok(&th.client, &board.id, "암호화문서.hwp", &encrypted_hwp).await;

    let files = [contract_id.as_str(), &pdf_id, &enc_id];
    let card = card_of(th, &board.id, "계약 검토", "카드 개요", &files).await;

    let notice_payload = build_simple_hwp(&["별첨 한글안내문키워드 포함"]);
    let notice_id = upload_ok(&th.client, &board.id, "안내문.hwp", &notice_payload).await;
    let attachments = attachments_of(&board.id, &card.id);
    let attached = json!({"fileId": notice_id});
    let _: Block = th.client.post(&attachments, &attached).await.created_json();
    card.id
}

async fn seed_wiki_and_course_attachments(th: &TestServer) -> (String, String) {
    let wiki = new_wiki(&th.client).await;
    let document = r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>회의록 본문</w:t></w:r></w:p></w:body></w:document>"#;
    let footnotes = r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote><w:p><w:r><w:t>워드각주고유키워드</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
    let minutes_payload = build_docx(document, &[("word/footnotes.xml", footnotes)]);
    let minutes_id = upload_ok(&th.client, &wiki, "회의록.docx", &minutes_payload).await;
    let page = new_page(&th.client, &wiki, "", "위키 문서", "초기").await;
    let at = format!("{TEST_WS}/wikis/{wiki}/pages/{}", page.id);
    let body = body_with_files("위키 개요", &[&minutes_id]);
    write_body(th, &at, json!(page.updated_at), body).await;

    let course = json!({"visibility": "open", "title": "강의"});
    let course_res = th.client.post(&format!("{TEST_WS}/courses"), &course).await;
    course_res.check_created();
    let course = course_res.value();
    let course_id = course["id"].as_str().expect("course id");
    let pieces = [
        DocPiece::Cp1252(b"LegacyWordToken "),
        DocPiece::Utf16("구형워드강의핵심"),
    ];
    let lecture_payload = build_doc(&pieces, DocTable::Table1, DocProtection::Plain);
    let lecture_id = upload_ok(&th.client, course_id, "강의안.doc", &lecture_payload).await;
    let units = format!("{TEST_WS}/courses/{course_id}/units");
    let unit = json!({"kind": "unit", "parentId": "", "title": "1단원"});
    let unit: Unit = th.client.post(&units, &unit).await.created_json();
    let at = format!("{units}/{}", unit.id);
    let body = body_with_files("단원 개요", &[&lecture_id]);
    write_body(th, &at, json!(unit.updated_at), body).await;
    (page.id, unit.id)
}

async fn seed_private_board_and_diary_attachments(th: &TestServer) -> (String, String) {
    let priv_board = board_of(th, Private, "Secret Board").await;
    let priv_hwpx = build_simple_hwpx(&["비공개보드첨부비밀"]);
    let priv_file = upload_ok(&th.client, &priv_board.id, "비공개.hwpx", &priv_hwpx).await;
    card_of(th, &priv_board.id, "비밀", "비밀", &[&priv_file]).await;

    let mut steps = Steps::of(th);
    let workspaces = steps.run("GET /users/me/workspaces => 200").await;
    let workspaces: Vec<UserWorkspace> = workspaces.json();
    let personal_ws = workspaces.iter().find(|w| w.kind == OrgKind::Personal);
    let personal_ws = personal_ws.expect("personal workspace").id.clone();
    steps.name("own", &personal_ws);
    let made = r#"POST /w/{own}/diaries {"title": "일기"} => 201 | diary=/id"#;
    steps.run(made).await;
    let diary_hwpx = build_simple_hwpx(&["개인일기첨부기밀"]);
    let (diary_id, name) = (steps.named("diary"), "일기첨부.hwpx");
    let res = upload_in(&th.client, &personal_ws, diary_id, name, &diary_hwpx).await;
    res.check_created();
    let body = body_with_files("오늘 기록", &[&uploaded_id(&res)]);
    steps.name("body", body.to_string());
    let asked = r#"
POST /w/{own}/diaries/{diary}/entries {"date": "2026-12-01", "place": "집"} => 201
    | entry=/id | /updatedAt number | read=/updatedAt
PATCH /w/{own}/diaries/{diary}/entries/{entry} {"readAt": {read}, "body": {body}} => 200"#;
    steps.run(asked).await;
    (personal_ws, steps.named("entry").to_owned())
}

/// DB search finds parent cards, wiki pages, course units, and personal diary entries by
/// `.hwpx`, `.hwp`, `.docx`, `.doc` contents and any attachment's filename, shows
/// `[filename] …` snippets even for deep-in-file matches, fails open on encrypted HWP
/// uploads, and preserves private-board and personal-diary isolation.
#[tokio::test]
async fn db_search_indexes_hwp_hwpx_docx_doc_filenames_and_all_parent_kinds() {
    let th = unlimited().await;

    let card_id = seed_board_card_attachments(&th).await;
    let (page_id, unit_id) = seed_wiki_and_course_attachments(&th).await;
    let (personal_ws, entry_id) = seed_private_board_and_diary_attachments(&th).await;

    // A deep hwpx match finds the card, its snippet showing `[filename] …`.
    let deep = one_hit(&th, TEST_WS, "심층특약키워드", "[계약서.hwpx] …").await;
    assert_eq!(of(&deep), (card_id.as_str(), HitKind::Card));
    assert!(has_matched(&deep, "심층특약키워드"));

    let hwp = one_hit(&th, TEST_WS, "한글안내문키워드", "[안내문.hwp] ").await;
    assert_eq!(hwp.id, card_id);

    let pdf = one_hit(&th, TEST_WS, "연간예산안", "").await;
    assert_eq!(pdf.id, card_id);
    assert!(joined_snippet(&pdf).contains("[연간예산안.pdf]"));
    assert!(has_matched(&pdf, "연간예산안"));

    assert_eq!(hits(&th, TEST_WS, "암호화비공개문구").await, EMPTY_HITS);
    assert_eq!(count(&th, "암호화문서").await, 1);

    let minutes = one_hit(&th, TEST_WS, "워드각주고유키워드", "[회의록.docx] ").await;
    assert_eq!(of(&minutes), (page_id.as_str(), HitKind::Page));

    let lecture = "구형워드강의핵심 LegacyWordToken";
    let lecture = one_hit(&th, TEST_WS, lecture, "[강의안.doc] ").await;
    assert_eq!(of(&lecture), (unit_id.as_str(), HitKind::Unit));

    let theirs = hits_as(&th, &th.client2, TEST_WS, "비공개보드첨부비밀").await;
    assert_eq!(theirs, EMPTY_HITS);
    let own = format!("/w/{personal_ws}");
    let diary = one_hit(&th, &own, "개인일기첨부기밀", "[일기첨부.hwpx] ").await;
    assert_eq!(of(&diary), (entry_id.as_str(), HitKind::Entry));
    assert_eq!(hits(&th, TEST_WS, "개인일기첨부기밀").await, EMPTY_HITS);
    let theirs = hits_as(&th, &th.client2, TEST_WS, "개인일기첨부기밀").await;
    assert_eq!(theirs, EMPTY_HITS);

    th.teardown().await;
}

async fn setup_version_test_card(th: &TestServer) -> (Container, Card, Block, String, String) {
    let board = board_of(th, Open, "Versions Board").await;
    let policy = build_simple_hwp(&["초판독점키워드 내용"]);
    let policy_id = upload_ok(&th.client, &board.id, "규정.hwp", &policy).await;
    let body_doc = build_simple_hwpx(&["본문첨부제거대상"]);
    let body_doc_id = upload_ok(&th.client, &board.id, "첨부.hwpx", &body_doc).await;
    let card = card_of(th, &board.id, "버전 테스트", "개요", &[&body_doc_id]).await;
    let attachments = attachments_of(&board.id, &card.id);
    let attached = json!({"fileId": policy_id});
    let att: Block = th.client.post(&attachments, &attached).await.created_json();
    (board, card, att, policy_id, body_doc_id)
}

/// Saving a new HWP version updates extracted search text, restoring an older version
/// restores its extracted text, removing an attachment from the body excludes it from
/// search while keeping GC/download intact via `body_versions`, and deleting/restoring a
/// sidebar attachment updates search immediately.
#[tokio::test]
async fn db_search_reflects_file_versions_restore_removal_and_sidebar_trash() {
    let th = unlimited().await;
    let (board, card, att, policy_id, body_doc_id) = setup_version_test_card(&th).await;

    assert_eq!(count(&th, "초판독점키워드").await, 1);
    assert_eq!(count(&th, "본문첨부제거대상").await, 1);

    let v2 = build_simple_hwp(&["개정판신규키워드 내용"]);
    let upload_v2 = upload_ok(&th.client, &board.id, "규정_v2.hwp", &v2).await;
    add_version(&th, &board.id, &policy_id, &upload_v2).await;
    assert_eq!(count(&th, "개정판신규키워드").await, 1);
    assert_eq!(hits(&th, TEST_WS, "초판독점키워드").await, EMPTY_HITS);

    let files = format!("{TEST_WS}/containers/{}/files", board.id);
    let restore = format!("{files}/{policy_id}/versions/1/restore");
    let base = json!({"baseVersion": 2});
    th.client.post(&restore, &base).await.check_ok();
    assert_eq!(count(&th, "초판독점키워드").await, 1);
    assert_eq!(hits(&th, TEST_WS, "개정판신규키워드").await, EMPTY_HITS);

    let kept = th.app.store().keep_body_version(&card.id).await;
    kept.expect("keep body version");
    let at = format!("{TEST_WS}/cards/{}", card.id);
    write_body(&th, &at, json!(card.updated_at), plain_body("첨부 제거 후")).await;
    assert_eq!(hits(&th, TEST_WS, "본문첨부제거대상").await, EMPTY_HITS);
    let kept = format!("{files}/{body_doc_id}");
    th.client.get(&kept).await.check_ok();

    let attachment = format!("{}/{}", attachments_of(&board.id, &card.id), att.id);
    let deleted = th.client.delete(&attachment).await;
    deleted.check_status(StatusCode::NO_CONTENT);
    assert_eq!(hits(&th, TEST_WS, "초판독점키워드").await, EMPTY_HITS);
    let restore = format!("{attachment}/restore");
    th.client.post(&restore, &json!({})).await.check_ok();
    assert_eq!(count(&th, "초판독점키워드").await, 1);

    th.teardown().await;
}

/// The full attachment lifecycle: upload, a deep-snippet search, a new version, and the
/// removal of the files from the card, each found as it is right after it is written.
async fn verify_attachment_lifecycle(th: &TestServer, engine_name: &str) {
    let board = board_of(th, Open, &format!("{engine_name} Board")).await;

    let filler = "긴문서서문내용 ".repeat(260);
    let deep_payload = build_simple_hwpx(&[&filler, "엔진심층키워드 본문"]);
    let deep_file_id = upload_ok(&th.client, &board.id, "심층계약서.hwpx", &deep_payload).await;
    let memo = build_simple_hwp(&["엔진초판키워드"]);
    let memo_id = upload_ok(&th.client, &board.id, "공문.hwp", &memo).await;
    let files = [deep_file_id.as_str(), &memo_id];
    let card = card_of(th, &board.id, "엔진 카드", "카드 앞부분", &files).await;

    // The deep hwpx match is the parent card: its snippet must start with `[filename] …`.
    let deep = one_hit(th, TEST_WS, "엔진심층키워드", "[심층계약서.hwpx] …").await;
    assert_eq!(deep.id, card.id, "{engine_name}: parent card hit");
    let highlighted = has_matched(&deep, "엔진심층키워드");
    assert!(highlighted, "{engine_name}: deep match highlighted");

    // The first version of the hwp is indexed, and its snippet starts with the filename.
    one_hit(th, TEST_WS, "엔진초판키워드", "[공문.hwp] ").await;

    let v2 = build_simple_hwp(&["엔진개정키워드"]);
    let upload_v2 = upload_ok(&th.client, &board.id, "공문_v2.hwp", &v2).await;
    add_version(th, &board.id, &memo_id, &upload_v2).await;

    let found = count(th, "엔진개정키워드").await;
    assert_eq!(found, 1, "{engine_name}: v2 keyword indexed");
    let replaced = hits(th, TEST_WS, "엔진초판키워드").await;
    assert_eq!(replaced, EMPTY_HITS, "{engine_name}: replaced v1 gone");

    let at = format!("{TEST_WS}/cards/{}", card.id);
    write_body(th, &at, json!(card.updated_at), plain_body("첨부 없음")).await;

    let removed = hits(th, TEST_WS, "엔진개정키워드").await;
    assert_eq!(removed, EMPTY_HITS, "{engine_name}: removed hwp gone");
    let removed = hits(th, TEST_WS, "엔진심층키워드").await;
    assert_eq!(removed, EMPTY_HITS, "{engine_name}: removed hwpx gone");
}

#[tokio::test]
async fn attachments_revisions_and_deep_snippets_are_found_as_they_are_written() {
    let th = started().await;
    verify_attachment_lifecycle(&th, "database").await;
    th.teardown().await;
}

/// Imports an archive of Notion into the test workspace.
async fn import_notion(client: &Client, bytes: &[u8]) {
    let upload = tus_upload_import(client, TEST_WORKSPACE_ID, "notion.zip", bytes).await;
    let asked = json!({"uploadId": upload.expect("TUS import upload"), "format": "notion"});
    let at = format!("{TEST_WS}/archive/import");
    let imported = client.post(&at, &asked).await;
    imported.check_ok();
}

async fn verify_notion_docx_import(th: &TestServer) {
    let docx_bytes = build_simple_docx(&["노션스테이징첨부키워드 본문"]);
    let guide: &[u8] =
        b"# Guide\n\nSee [Spec](Guide%200123456789abcdef0123456789abcdef/spec.docx).\n";
    let spec = "Export/Guide 0123456789abcdef0123456789abcdef/spec.docx";
    let notion_zip = build_zip(&[
        ("Export/Guide 0123456789abcdef0123456789abcdef.md", guide),
        (spec, docx_bytes.as_slice()),
    ]);
    import_notion(&th.client, &notion_zip).await;
    // An imported Notion wiki page with a .docx attachment must be searchable, and its
    // snippet carries the filename.
    let notion = one_hit(th, TEST_WS, "노션스테이징첨부키워드", "[spec.docx] ").await;
    assert_eq!(notion.kind, HitKind::Page, "an imported Notion page");
}

/// Native `.fvoci` export/import round-trip, staged external (Notion ZIP) import, and
/// board duplication all extract or preserve `files.search_text` so imported and copied
/// `.hwpx`/`.docx` attachments are content-searchable identically to direct uploads.
#[tokio::test]
async fn imported_native_and_notion_archives_and_board_copies_are_attachment_searchable() {
    let th = unlimited().await;

    let board = board_of(&th, Open, "RoundTrip Board").await;
    let hwpx_bytes = build_simple_hwpx(&["네이티브이관첨부키워드 본문"]);
    let file_id = upload_ok(&th.client, &board.id, "이관계약서.hwpx", &hwpx_bytes).await;
    let original_card = card_of(&th, &board.id, "이관 카드", "개요", &[&file_id]).await;

    let to = format!("?asTemplate=false&toWorkspace={TEST_WORKSPACE_ID}");
    let duplicated = duplicate_board(&th.client, &board.id, &to).await;
    duplicated.check_created();
    // Both the original and the duplicated board's cards are attachment-searchable.
    let found = count(&th, "네이티브이관첨부키워드").await;
    assert_eq!(found, 2, "the original and the duplicate");

    let export = format!("{TEST_WS}/containers/{}/archive/export", board.id);
    let exported = th.client.get(&export).await;
    exported.check_ok();
    let archive_bytes = exported.body;

    let existing_boards = th.client.get(&format!("{TEST_WS}/boards")).await;
    let existing_boards: Vec<Container> = existing_boards.ok_json();
    for b in existing_boards {
        let at = format!("{TEST_WS}/containers/{}", b.id);
        let deleted = th.client.delete(&at).await;
        deleted.check_status(StatusCode::NO_CONTENT);
    }
    let found = hits(&th, TEST_WS, "네이티브이관첨부키워드").await;
    assert_eq!(found, EMPTY_HITS);

    let imported = import(&th.client, TEST_WORKSPACE_ID, &archive_bytes).await;
    imported.check_ok();
    // The imported native card must be searchable, and its snippet carries the filename.
    let query = "네이티브이관첨부키워드";
    let native = one_hit(&th, TEST_WS, query, "[이관계약서.hwpx] ").await;
    assert_ne!(native.id, original_card.id, "the newly imported copy");

    verify_notion_docx_import(&th).await;
    th.teardown().await;
}

/// Uploading a macOS NFD `.hwpx` containing NFD Korean body text indexes both filename and
/// body as NFC so `⌘K` search hits under both NFC and NFD queries with an NFC snippet.
#[tokio::test]
async fn db_search_matches_macos_nfd_uploaded_attachment_filename_and_body() {
    let th = unlimited().await;
    let board = board_of(&th, Open, "NFC Search Board").await;

    let nfd_name = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}.hwpx";
    let nfd_keyword =
        "\u{110E}\u{1169}\u{110B}\u{1161}\u{11AB}\u{1100}\u{1165}\u{11B7}\u{1110}\u{1169}";
    let payload = build_simple_hwpx(&[&format!("부서 {nfd_keyword} 결과")]);
    let file_id = upload_ok(&th.client, &board.id, nfd_name, &payload).await;
    let card = card_of(&th, &board.id, "검색 카드", "개요", &[&file_id]).await;

    let nfd_title = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}";
    for query in ["회의록", nfd_title, "초안검토", nfd_keyword] {
        // Each must match the NFC-normalized attachment, the snippet with the NFC filename.
        let found = one_hit(&th, TEST_WS, query, "[회의록.hwpx]").await;
        assert_eq!(found.id, card.id, "matched card id for {query:?}");
    }
    th.teardown().await;
}

#[tokio::test]
async fn a_pdf_the_reader_of_pdfs_could_not_read_now_is_left_to_be_read_again() {
    // No reader of PDFs can be started: each reading is turned away, as a busy one is.
    let setup = Setup::native().configure(|config| {
        let reader = "/nonexistent/fvoci-pdf-reader".into();
        config.collab.worker_command = Some(WorkerCommand::of_executable(reader));
    });
    let th = setup.start().await.init_basic().await;
    let board = board_of(&th, Open, "Unread").await;
    let pdf = upload_ok(&th.client, &board.id, "unread.pdf", b"%PDF-1.7\nbinary").await;
    let org_id = crate::oidc::org_of(&th).await;
    let store = th.app.store().for_org(&org_id).expect("the organization");
    let record = store.get_file_record(&board.id, &pdf).await;
    let record = record.expect("the record");
    let taken = record.search_text_extracted;
    assert!(!taken, "not taken for a file with no text: {record:?}");
    th.teardown().await;
}
