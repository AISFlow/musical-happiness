//! Integration tests for Wave 11E MCP tools (`list_time_entries`, `save_time_entry`,
//! `delete_time_entry`, `list_unit_reviews`, `record_unit_review`, `get_file_text`),
//! covering organization isolation, attachment search, UTF-8 boundary
//! truncation, and 0% personal diary exposure.

use fvoci_model::{MAX_TIME_MILLIS, OrgRole, WorkspaceRole};
use fvoci_server::config::search::SearchSettings;
use fvoci_server::file_text::fixtures::{build_docx, build_simple_hwpx};
use serde_json::{Value, json};

use super::{agent_of, request, send};
use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::files::{upload_in, uploaded_id};
use crate::steps::Steps;
use crate::workspaces::another_organization;

pub(super) async fn rpc_code(client: &Client, tool: &str, arguments: &Value) -> i64 {
    let params = json!({"name": tool, "arguments": arguments});
    let answer: Value = send(client, &request("tools/call", &params))
        .await
        .ok_json();
    answer["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("expected JSON-RPC error for {tool} {arguments}: {answer}"))
}

pub(super) async fn join_another_org(th: &TestServer) -> String {
    let (store, their_workspace, _) = another_organization(th).await;
    let user = th.client.me().await.id;
    store
        .add_organization_member(&user, OrgRole::Member)
        .await
        .expect("join other organization");
    store
        .add_workspace_member(&their_workspace, &user, WorkspaceRole::Member)
        .await
        .expect("join other workspace");
    their_workspace
}

/// The steps on a server where the first user's agents `writer` and `reader`, and `other`
/// of the second user's, reach the workspace of the tests alone, which the arguments name
/// as `{in}`. `elsewhere` is a workspace of another organization the first user is in too.
async fn with_agents(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    for (who, client, scope) in [
        ("writer", &th.client, "write"),
        ("reader", &th.client, "read"),
        ("other", &th.client2, "write"),
    ] {
        let agent = agent_of(th, client, scope, &[TEST_WORKSPACE_ID]).await;
        steps.person(who, &agent);
    }
    steps.identify("member").await;
    steps.name("in", format!(r#""workspaceId": "{TEST_WORKSPACE_ID}""#));
    steps.name("elsewhere", join_another_org(th).await);
    steps
}

/// A `board` with a `card` and a `course` with a `unit` and a `chapter`, both of which
/// the second user administers too, a `wiki`, the second user's own `secret` board, and
/// two entries that are not of the workspace: `in-root` of the other one, `of-none` of none.
async fn time_scene(steps: &mut Steps) {
    let asked = r#"
POST {ws}/boards {"visibility": "private"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "Sprint Task"} => 201 | card=/id
POST {ws}/courses {"visibility": "private", "title": "Rust 101"} => 201 | course=/id
POST {ws}/courses/{course}/units {"kind": "unit", "title": "Ownership"} => 201 | unit=/id
POST {ws}/courses/{course}/units {"kind": "chapter", "title": "Part 1"} => 201 | chapter=/id
POST {ws}/wikis {"visibility": "private"} => 201 | wiki=/id
POST {ws}/containers/{board}/members {"containerId": "{board}", "userId": "{member}", "role": "admin"} => 200
POST {ws}/containers/{course}/members {"containerId": "{course}", "userId": "{member}", "role": "admin"} => 200
member: POST {ws}/boards {"title": "Secret", "visibility": "private"} => 201 | secret=/id"#;
    steps.run(asked).await;
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    let asked = r#"
POST /users/me/time/entries {"workspaceId": "{root-workspace}", "kind": "work", "startedAt": 100000, "endedAt": 160000,
  "note": "root only"} => 201 | in-root=/id
POST /users/me/time/entries {"kind": "other", "startedAt": 100000, "endedAt": 130000, "note": "own"} => 201
  | of-none=/id"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn time_entries_mcp_crud_filters_summary_and_isolation() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_agents(&th).await;
    time_scene(&mut steps).await;
    let asked = r#"
writer: TOOL save_time_entry {{in}, "containerId": "{board}", "blockId": "{card}", "kind": "work", "startedAt": 10000,
  "endedAt": 40000, "note": "deep work"} => 200 | has {"targetKind": "card", "targetTitle": "Sprint Task"} | on-card=/id
writer: TOOL save_time_entry {{in}, "blockId": "{unit}", "kind": "study", "startedAt": 50000, "endedAt": 110000,
  "note": "borrowing"} => 200 | has {"targetKind": "unit", "containerId": "{course}"} | on-unit=/id
writer: TOOL save_time_entry {{in}, "kind": "lecture", "startedAt": 120000, "endedAt": 150000} => 200
  | /targetKind is null
writer: TOOL save_time_entry {{in}, "entryId": "{on-card}", "kind": "work", "endedAt": 50000, "note": "updated note"}
  => 200 | has {"endedAt": 50000, "note": "updated note"}
# All of the workspace, clipped to a window, and of one unit.
reader: TOOL list_time_entries {{in}} => 200 | /summary has {"count": 3, "totalMs": 130000}
  | /summary/byKind has {"work": 40000, "study": 60000, "lecture": 30000}
reader: TOOL list_time_entries {{in}, "from": 30000, "to": 69999} => 200
  | /summary has {"count": 2, "totalMs": 40000}
reader: TOOL list_time_entries {{in}, "blockId": "{unit}", "kind": "study", "page": 1, "perPage": 1} => 200
  | /entries/*/id is ["{on-unit}"]
POST /users/me/time/start {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work"} => 201
  | running=/entry/id | /entry/startedAt number | started=/entry/startedAt"#;
    steps.run(asked).await;
    let started: i64 = steps.named("started").parse().expect("a time");
    steps.name("stopped", (started + 5_000).to_string());
    steps.name("targetless", r#""startedAt": 1000, "endedAt": 2000"#);
    let asked = r#"
writer: TOOL save_time_entry {{in}, "entryId": "{running}", "endedAt": {stopped}} => 200 | /endedAt is {stopped}
writer: TOOL delete_time_entry {{in}, "entryId": "{running}"} => 200 | is {"deleted": true, "id": "{running}"}
writer: TOOL delete_time_entry {{in}, "entryId": "{running}"} => 404
# Another's agent sees none of them, and what is not of the workspace is not found.
other: TOOL list_time_entries {{in}} => 200 | /entries is []
other: TOOL save_time_entry {{in}, "entryId": "{on-card}", "note": "nope"} => 404
other: TOOL delete_time_entry {{in}, "entryId": "{on-card}"} => 404
writer: TOOL save_time_entry {{in}, "entryId": "{in-root}", "note": "nope"} => 404
writer: TOOL delete_time_entry {{in}, "entryId": "{in-root}"} => 404
writer: TOOL save_time_entry {{in}, "entryId": "{of-none}", "note": "nope"} => 404
writer: TOOL delete_time_entry {{in}, "entryId": "{of-none}"} => 404
writer: TOOL save_time_entry {{in}, "containerId": "{secret}", "kind": "work", {targetless}} => 404
writer: TOOL save_time_entry {{in}, "containerId": "{wiki}", "kind": "study", {targetless}} => 404
writer: TOOL save_time_entry {{in}, "blockId": "{chapter}", "kind": "study", {targetless}} => 404
writer: TOOL save_time_entry {"workspaceId": "{root-workspace}", "kind": "work", {targetless}} => 404
writer: TOOL list_time_entries {"workspaceId": "{elsewhere}"} => 404
writer: TOOL save_time_entry {"workspaceId": "{elsewhere}", "kind": "work", {targetless}} => 404
writer: TOOL delete_time_entry {"workspaceId": "{elsewhere}", "entryId": "{unknown}"} => 404
# What is no call of the tools.
reader: MISCALL list_time_entries {{in}, "page": 0} => 200 | /code is -32602
writer: MISCALL save_time_entry {{in}, "entryId": "{on-card}"} => 200 | /code is -32602
writer: MISCALL save_time_entry {{in}, "entryId": "{on-card}", "containerId": "{board}", "note": "x"} => 200
  | /code is -32602
writer: MISCALL save_time_entry {{in}, "kind": "work"} => 200 | /code is -32602
writer: TOOL save_time_entry {{in}, "kind": "work", {targetless}, "note": "bad\u0000note"} => 400
reader: TOOL list_time_entries {{in}, "blockId": "a\u0000b"} => 200 | /entries is []"#;
    steps.run(asked).await;
    let edges = [i64::MIN, -1, MAX_TIME_MILLIS + 1, i64::MAX].map(|edge| edge.to_string());
    let out_of_time = r#"
reader: TOOL list_time_entries {{in}, "from": {edge}} => 400
writer: TOOL save_time_entry {{in}, "kind": "work", "startedAt": {edge}, "endedAt": 1000} => 400"#;
    let edges = edges.each_ref().map(String::as_str);
    steps.each("edge", &edges, out_of_time).await;
    th.teardown().await;
}

#[tokio::test]
async fn unit_reviews_mcp_schedule_list_complete_and_isolation() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_agents(&th).await;
    let asked = r#"
POST {ws}/courses {"visibility": "private", "title": "Algorithms"} => 201 | c=/id
POST {ws}/courses/{c}/units {"kind": "unit", "title": "Graphs"} => 201 | u=/id
POST {ws}/courses/{c}/units {"kind": "chapter", "title": "Ch 1"} => 201 | chapter=/id
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "admin"} => 200
writer: TOOL record_unit_review {{in}, "courseId": "{c}", "unitId": "{u}", "scheduledDate": "2020-01-01",
  "intervalDays": 1} => 200 | r=/review/id | /review/intervalDays is 1 | /review/completedAt is null
reader: TOOL list_unit_reviews {{in}, "courseId": "{c}", "unitId": "{u}", "status": "pending"} => 200 | /reviews len 1
reader: TOOL list_unit_reviews {{in}} => 200 | /today with - | /reviews/0/id is "{r}"
  | /reviews/0/suggestedNextIntervalDays is 3
writer: TOOL record_unit_review {{in}, "courseId": "{c}", "reviewId": "{r}", "scheduleNextIntervalDays": 3} => 200
  | /review/completedAt number | /suggestedNextIntervalDays is 3 | /nextReview/intervalDays is 3
# A second time it makes no other.
writer: TOOL record_unit_review {{in}, "courseId": "{c}", "reviewId": "{r}", "scheduleNextIntervalDays": 7} => 200
  | /nextReview is null
reader: TOOL list_unit_reviews {{in}, "courseId": "{c}", "status": "completed"} => 200 | /reviews len 1
reader: TOOL list_unit_reviews {{in}, "courseId": "{c}", "status": "pending"} => 200 | /reviews len 1
# A course that is open and not joined is read without reviews, and none is recorded there.
member: POST {ws}/courses {"visibility": "open", "title": "Open Physics"} => 201 | open=/id
member: POST {ws}/courses/{open}/units {"kind": "unit", "title": "Mechanics"} => 201 | open-unit=/id
member: POST {ws}/courses {"visibility": "private", "title": "Secret Seminar"} => 201 | secret=/id
POST {ws}/boards {"visibility": "private"} => 201 | board=/id
reader: TOOL list_unit_reviews {{in}, "courseId": "{open}"} => 200 | /reviews is []
writer: TOOL record_unit_review {{in}, "courseId": "{open}", "unitId": "{open-unit}", "intervalDays": 1} => 403
  | because join_required
# The reviews are their owner's alone, in a course another administers too.
other: TOOL list_unit_reviews {{in}, "courseId": "{c}"} => 200 | /reviews is []
other: TOOL record_unit_review {{in}, "courseId": "{c}", "reviewId": "{r}"} => 404
writer: TOOL list_unit_reviews {{in}, "courseId": "{secret}"} => 404
writer: TOOL list_unit_reviews {{in}, "courseId": "{board}"} => 404
writer: TOOL record_unit_review {{in}, "courseId": "{secret}", "unitId": "{unknown}", "intervalDays": 1} => 404
writer: TOOL record_unit_review {{in}, "courseId": "{c}", "unitId": "{chapter}", "intervalDays": 1} => 404
reader: TOOL list_unit_reviews {"workspaceId": "{elsewhere}"} => 404
# What is no call of the tools.
writer: MISCALL list_unit_reviews {{in}, "status": "pending"} => 200 | /code is -32602
writer: MISCALL record_unit_review {{in}, "courseId": "{c}"} => 200 | /code is -32602
writer: MISCALL record_unit_review {{in}, "courseId": "{c}", "reviewId": "{r}", "unitId": "{u}"} => 200
  | /code is -32602
writer: MISCALL record_unit_review {{in}, "courseId": "{c}", "reviewId": "{r}", "intervalDays": 3} => 200
  | /code is -32602
writer: MISCALL record_unit_review {{in}, "courseId": "{c}", "unitId": "{u}", "scheduleNextIntervalDays": 3} => 200
  | /code is -32602
writer: TOOL record_unit_review {{in}, "courseId": "{c}", "unitId": "{u}", "intervalDays": 0} => 400
reader: TOOL list_unit_reviews {{in}, "courseId": "{c}", "unitId": "a\u0000b"} => 200 | /reviews is []"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Uploads a file as `who`, which is `name` from then on, and `in-name` the body that
/// says `words` and has the file.
async fn upload_as(
    steps: &mut Steps,
    who: &str,
    (workspace, container): (&str, &str),
    (name, filename, words): (&str, &str, &str),
    bytes: &[u8],
) {
    let (workspace, container) = (steps.named(workspace), steps.named(container));
    let uploaded = upload_in(steps.client(who), workspace, container, filename, bytes).await;
    uploaded.check_created();
    let id = uploaded_id(&uploaded);
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": words}]},
        {"type": "file", "attrs": {"fileId": id}},
    ]});
    steps.name(&format!("in-{name}"), body.to_string());
    steps.name(name, id);
}

/// Files of every kind, in a card, a page, a course, another's private board (`secret`)
/// and the first user's own `diary` in their workspace `own`.
async fn attachment_scene(steps: &mut Steps) {
    let own = crate::own_space::own_workspace(steps.client("")).await;
    steps.name("own", own.id);
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | board=/id
POST {ws}/wikis {"visibility": "private"} => 201 | wiki=/id
POST {ws}/courses {"visibility": "open", "title": "문서 강의"} => 201 | course=/id
member: POST {ws}/boards {"title": "Secret", "visibility": "private"} => 201 | secret=/id
POST /w/{own}/diaries {"title": "내 일기"} => 201 | diary=/id"#;
    steps.run(asked).await;
    let long = "가나다라마바사아자차카타파하 ".repeat(1500);
    assert!(
        long.len() > 32 * 1024,
        "fixture must exceed 32 KiB: {}",
        long.len()
    );
    let docx = build_docx(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>회의 본문</w:t></w:r></w:p></w:body></w:document>"#,
        &[(
            "word/footnotes.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote><w:p><w:r><w:t>워드각주MCP고유키워드</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        )],
    );
    let hwpx = |lines: &[&str]| build_simple_hwpx(lines);
    let contract = hwpx(&["제1조 계약 핵심 내용", "특약키워드MCP검증"]);
    for (who, place, file, bytes) in [
        (
            "",
            ("workspace", "board"),
            ("hwpx", "계약서.hwpx", "카드 본문"),
            contract,
        ),
        (
            "",
            ("workspace", "board"),
            ("pdf", "예산안.pdf", ""),
            b"%PDF-1.7\nbinary".to_vec(),
        ),
        (
            "",
            ("workspace", "wiki"),
            ("docx", "회의록.docx", "위키 본문"),
            docx,
        ),
        (
            "",
            ("workspace", "course"),
            ("long", "장문교재.hwpx", ""),
            hwpx(&[&long]),
        ),
        (
            "member",
            ("workspace", "secret"),
            ("private", "비공개.hwpx", "비밀"),
            hwpx(&["비공개첨부비밀문구"]),
        ),
        (
            "",
            ("own", "diary"),
            ("diary-file", "일기비밀첨부.hwpx", "오늘 일기"),
            hwpx(&["개인일기첨부기밀MCP"]),
        ),
    ] {
        upload_as(steps, who, place, file, &bytes).await;
    }
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "계약 검토", "body": {in-hwpx}} => 201 | card=/id
POST {ws}/wikis/{wiki}/pages {"title": "위키 회의록", "parentId": ""} => 201 | page=/id | /updatedAt number | read=/updatedAt
PATCH {ws}/wikis/{wiki}/pages/{page} {"readAt": {read}, "body": {in-docx}} => 200
member: POST {ws}/boards/{secret}/cards {"title": "비밀카드", "body": {in-private}} => 201
POST /w/{own}/diaries/{diary}/entries {"date": "2026-12-01", "place": "집"} => 201 | entry=/id | /updatedAt number | read=/updatedAt
PATCH /w/{own}/diaries/{diary}/entries/{entry} {"readAt": {read}, "body": {in-diary-file}} => 200"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn get_file_text_and_search_workspace_attachments_and_diary_zero_exposure() {
    let unlimited = SearchSettings {
        search_requests_per_second: 0,
        ..SearchSettings::default()
    };
    let setup = Setup::native().search(unlimited);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_agents(&th).await;
    attachment_scene(&mut steps).await;
    fvoci_server::search::tend(&th.app).await; // The files are analyzed off the upload.
    let asked = r#"
# The owner's session finds the attachment of the diary.
GET /w/{own}/search?q=개인일기첨부기밀MCP => 200 | len 1
POST /users/me/api-tokens {"name": "own-agent", "scope": "read", "workspaceIds": ["{workspace}"],
  "allowPersonalSpace": true, "password": "{password}"} => 201 | own-token=/token"#;
    steps.run(asked).await;
    let own_reader = th.client_with_token(steps.named("own-token"));
    steps.person("own-reader", &own_reader);
    let asked = r#"
reader: TOOL get_file_text {{in}, "containerId": "{board}", "fileId": "{hwpx}"} => 200
  | has {"fileId": "{hwpx}", "name": "계약서.hwpx", "extension": ".hwpx", "truncated": false}
  | /searchText with 특약키워드MCP검증
reader: TOOL get_file_text {{in}, "containerId": "{wiki}", "fileId": "{docx}"} => 200
  | has {"name": "회의록.docx", "truncated": false} | /searchText with 워드각주MCP고유키워드
reader: TOOL get_file_text {{in}, "containerId": "{board}", "fileId": "{pdf}"} => 200
  | has {"name": "예산안.pdf", "searchText": "", "truncated": false}
reader: TOOL search_workspace {{in}, "q": "특약키워드MCP검증"} => 200 | /hits/0/id is "{card}"
  | /hits/0/snippet with 계약서.hwpx
reader: TOOL search_workspace {{in}, "q": "워드각주MCP고유키워드"} => 200 | /hits/0/id is "{page}"
  | /hits/0/snippet with 회의록.docx
reader: TOOL get_file_text {{in}, "containerId": "{course}", "fileId": "{long}"} => 200
  | has {"name": "장문교재.hwpx", "truncated": true}"#;
    let long = steps.run(asked).await.value();
    let excerpt = long["searchText"].as_str().expect("searchText");
    assert!(
        excerpt.len() <= 32 * 1024 && !excerpt.is_empty(),
        "truncated length out of bounds: {}",
        excerpt.len()
    );
    // What the agent cannot see is answered in the words of what is not there: a file of
    // another container, another's private board, and the diary, which no agent reads, not
    // even one that is allowed the personal space.
    let asked = r#"
reader: TOOL get_file_text {{in}, "containerId": "{unknown}", "fileId": "{unknown}"} => 404 | nothing=/detail
reader: TOOL get_file_text {{in}, "containerId": "{board}", "fileId": "{docx}"} => 404
reader: TOOL get_file_text {{in}, "containerId": "{board}", "fileId": "a\u0000b"} => 404
reader: TOOL get_file_text {{in}, "containerId": "{secret}", "fileId": "{private}"} => 404 | /detail is "{nothing}"
reader: TOOL search_workspace {{in}, "q": "비공개첨부비밀문구"} => 200 | /hits is []
own-reader: TOOL get_file_text {"workspaceId": "{own}", "containerId": "{diary}", "fileId": "{diary-file}"} => 404
  | /detail is "{nothing}"
own-reader: TOOL search_workspace {"workspaceId": "{own}", "q": "개인일기첨부기밀MCP"} => 200 | /hits is []
reader: TOOL get_file_text {"workspaceId": "{own}", "containerId": "{diary}", "fileId": "{diary-file}"} => 404
reader: TOOL get_file_text {"workspaceId": "{elsewhere}", "containerId": "{unknown}", "fileId": "{unknown}"} => 404
reader: TOOL get_file_text {{in}, "containerId": "a\u0000b", "fileId": "{hwpx}"} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn create_workspace_time_entry_enforces_workspace_reach_defense_in_depth() {
    use fvoci_model::{ContainerKinds, CreateTimeEntryRequest, TimeEntryKind, TimeEntryPatch};
    use fvoci_server::app::{App, DEFAULT_PER_PAGE, ListPage, TimeEntryQuery};
    use fvoci_server::error::ErrorKind;

    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_agents(&th).await;
    time_scene(&mut steps).await;
    let user_id = th.client.me().await.id;
    let user = user_id.as_str();
    let org_handle = th.app.clone().capped_to(ContainerKinds::SHARED);
    let test_ws_handle = org_handle.in_workspace(TEST_WORKSPACE_ID);
    let root_ws_handle = org_handle.in_workspace(ROOT_WORKSPACE_ID);
    let of = |name: Option<&str>| name.map(|name| steps.named(name).to_owned());
    let create = async |handle: &App, workspace: &str, container, block| {
        let request = CreateTimeEntryRequest {
            workspace_id: (workspace == TEST_WORKSPACE_ID).then(|| workspace.to_owned()),
            container_id: of(container),
            block_id: of(block),
            kind: TimeEntryKind::Work,
            started_at: 10_000,
            ended_at: 20_000,
            note: "an attempt".to_owned(),
        };
        let admin = WorkspaceRole::Admin;
        let made = handle.create_workspace_time_entry(user, workspace, admin, &request);
        made.await
    };

    // A handle scoped to `TEST_WORKSPACE_ID` refuses `ROOT_WORKSPACE_ID` even for an entry
    // without a target. One of the organization (`reach.workspace == None`) refuses for
    // `ROOT_WORKSPACE_ID` a container or a block that belongs to `TEST_WORKSPACE_ID`.
    for (handle, container, block) in [
        (&test_ws_handle, None, None),
        (&org_handle, Some("board"), None),
        (&org_handle, None, Some("card")),
    ] {
        let refused = create(handle, ROOT_WORKSPACE_ID, container, block).await;
        let error = refused.expect_err("out of reach");
        let of = (container, block);
        assert_eq!(error.kind(), ErrorKind::NotFound, "{of:?}: {error:?}");
    }

    // Within reach it is made, and not listed, patched or deleted from out of reach.
    let created = create(
        &test_ws_handle,
        TEST_WORKSPACE_ID,
        Some("board"),
        Some("card"),
    )
    .await;
    let created = created.expect("in-reach create succeeds");
    assert_eq!(
        created.workspace_id.as_deref(),
        Some(TEST_WORKSPACE_ID),
        "created time entry must record target workspace_id"
    );
    let page = ListPage {
        page: 0,
        per_page: DEFAULT_PER_PAGE,
    };
    let patch = TimeEntryPatch {
        note: Some("nope".to_owned()),
        ..TimeEntryPatch::default()
    };
    let (out, there) = (&root_ws_handle, TEST_WORKSPACE_ID);
    let query = TimeEntryQuery::default();
    let listed = out.list_workspace_time_entries(user, there, &query, page);
    let listed = listed.await.map(drop);
    let patched = out.patch_workspace_time_entry(user, there, &created.id, &patch);
    let patched = patched.await.map(drop);
    let deleted = out.delete_workspace_time_entry(user, there, &created.id);
    let deleted = deleted.await.map(drop);
    for (what, answer) in [("list", listed), ("patch", patched), ("delete", deleted)] {
        let error = answer.expect_err("out of reach");
        assert_eq!(error.kind(), ErrorKind::NotFound, "{what}: {error:?}");
    }
    th.teardown().await;
}
