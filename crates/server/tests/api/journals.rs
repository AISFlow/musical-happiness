//! End-to-end API integration tests for `ContainerKind::Journal` (`저널`):
//! personal & shared creation, visibility (`open`/`private`), guest isolation, multi-entry
//! chronological timeline pagination, tags, search, backlinks, knowledge graph, favorites,
//! public links, Markdown/archive export, optional AI assist, ELN SHA-256 revision sealing,
//! and MCP tools — while verifying personal `Diary` remains completely isolated.

use std::io::{Cursor, Read as _};

use serde_json::{Value, json};

use crate::ai::server_with;
use crate::api_tokens::agent_writing;
use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::diaries::text_of;
use crate::fake_anthropic::FakeAnthropic;
use crate::mcp::{called, refused};
use crate::plans::{check_plan_limit, on};
use crate::rooms::{Peer, QUIET};
use crate::steps::Steps;

/// The first user, whose own space has the path `own` and the identifier `own-space`, and
/// a diary there, `diary`.
async fn with_a_diary(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    let own = crate::own_space::own_workspace(&ts.client).await.id;
    steps.name("own", format!("/w/{own}"));
    steps.name("own-space", own);
    steps.run("POST {own}/diaries {} => 201 | diary=/id").await;
    steps
}

#[tokio::test]
async fn journals_work_in_personal_and_shared_workspaces_with_visibility_and_guest_rules() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_a_diary(&ts).await;
    steps.new_person(&ts, "guest").await;
    let guest = format!(
        "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{}' \
         AND workspace_id = '{ROOT_WORKSPACE_ID}'",
        steps.named("guest")
    );
    let set = ts.app.store().execute_unchecked(&guest).await;
    assert_eq!(set.expect("guest role set"), 1);
    // Personal space supports both Diary and Journal; shared workspace rejects Diary, and
    // defaults to visibility=open (team journal) and allows private. A regular member sees the
    // open journal, not the private one; a guest cannot create a journal, cannot see uninvited
    // open journals, and as a viewer of an invited one reads its entries and creates none.
    let asked = r#"
POST {own}/journals {"title": "Personal Dev Log"} => 201 | /kind is "journal"
POST {root}/diaries {} => 404
POST {root}/journals {"title": "Team Lab Notebook"} => 201 | has {"visibility": "open", "kind": "journal"} | open=/id
POST {root}/journals {"title": "Draft Bench Log", "visibility": "private"} => 201
  | /visibility is "private" | private=/id
member: GET {root}/journals => 200 | some {"id": "{open}"} | no {"id": "{private}"}
guest: POST {root}/journals {"title": "No"} => 403
guest: GET {root}/journals => 200 | is []
guest: GET {root}/journals/{open}/entries => 404
POST {root}/containers/{private}/members {"containerId": "{private}", "userId": "{guest}", "role": "viewer"} => 200
guest: GET {root}/journals => 200 | /*/id is ["{private}"]
guest: GET {root}/journals/{private}/entries => 200
guest: POST {root}/journals/{private}/entries {"title": "Denied"} => 403"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn journal_multi_entry_timeline_pagination_tags_validation_and_append() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    // Multiple entries on the same calendar day with backdated recordedAt, by pages after a
    // key, by normalized tag, and by a window of time; and the distinct tags.
    let asked = r##"
POST {root}/journals {"title": "R&D Log"} => 201 | j=/id
POST {root}/journals/{j}/entries {"title": "Sample prep", "recordedAt": 1765000000000,
  "tags": ["#PCR", "pcr", "Bench 1"], "body": {says Prep buffer}} => 201 | e1=/id | /updatedAt number | read-at=/updatedAt
POST {root}/journals/{j}/entries {"title": "Amplification", "recordedAt": 1765003600000,
  "tags": ["pcr", "qc"], "body": {says 35 cycles}} => 201 | e2=/id
POST {root}/journals/{j}/entries {"title": "Gel readout", "recordedAt": 1765007200000,
  "tags": ["qc"], "body": {says Clean band}} => 201 | e3=/id
GET {root}/journals/{j}/entries?limit=2 => 200 | /entries/*/id is ["{e3}", "{e2}"] | /hasMore is true
  | /nextBeforeRecordedAt number | before=/nextBeforeRecordedAt | before-id=/nextBeforeId
GET {root}/journals/{j}/entries?limit=2&beforeRecordedAt={before}&beforeId={before-id} => 200
  | /entries/*/id is ["{e1}"] | /hasMore is false
GET {root}/journals/{j}/entries?tag=%23PCR => 200 | /entries len 2
GET {root}/journals/{j}/entries?from=1765003600000&to=1765003600000 => 200 | /entries/*/id is ["{e2}"]
GET {root}/journals/{j}/tags => 200 | len 3 | /0/count is 2"##;
    steps.run(asked).await;
    steps.name("title", "a".repeat(301));
    let tags: Vec<String> = (0..11).map(|i| format!("tag{i}")).collect();
    steps.name("tags", json!(tags).to_string());
    steps.name("tag", "x".repeat(41));
    // Validation bounds: limit > 100, title > 300 chars, > 10 tags, tag > 40 chars,
    // body+appendBody. Then a transactional appendBody, and the entry to the trash and back.
    let asked = r#"
GET {root}/journals/{j}/entries?limit=101 => 400
POST {root}/journals/{j}/entries {"title": "{title}"} => 400
POST {root}/journals/{j}/entries {"tags": {tags}} => 400
POST {root}/journals/{j}/entries {"tags": ["{tag}"]} => 400
PATCH {root}/journals/{j}/entries/{e1} {"body": {says A}, "appendBody": {says B}, "readAt": {read-at}} => 400
PATCH {root}/journals/{j}/entries/{e1} {"appendBody": {says Appended observation}} => 200
GET {root}/journals/{j}/entries/{e1}?format=markdown => 200 | markdown=/bodyMarkdown
DELETE {root}/journals/{j}/entries/{e1} => 204
GET {root}/journals/{j}/trash/entries => 200 | /*/id is ["{e1}"]
POST {root}/journals/{j}/entries/{e1}/restore {} => 200"#;
    steps.run(asked).await;
    let markdown = steps.named("markdown");
    let appended = markdown.contains("Prep buffer") && markdown.contains("Appended observation");
    assert!(appended, "{markdown}");
    ts.teardown().await;
}

#[tokio::test]
async fn journal_search_backlinks_graph_favorites_public_links_and_exports() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_a_diary(&ts).await;
    // An entry that a second one references is found by search (Cmd+K) under
    // kind=journal_entry, has a backlink, and is a node of the knowledge graph with its
    // journal; both are favorites. The public read-only link on the shared journal works
    // anonymously and hides people. A personal-space journal allows opting into one, while the
    // personal diary rejects it. Duplication works (templates rejected).
    let asked = r#"
POST {root}/journals {"title": "Architecture Journal", "visibility": "open"} => 201 | j=/id
POST {root}/journals/{j}/entries {"title": "PostgreSQL Partitioning Decision", "recordedAt": 1765100000000,
  "tags": ["postgres"], "body": {says Partition keyset benchmark results for journal timeline.}} => 201 | target=/id
POST {root}/journals/{j}/entries {"title": "Follow-up benchmark", "recordedAt": 1765200000000, "body": {
  "type": "doc", "content": [{"type": "paragraph", "content": [
  {"type": "text", "text": "See "}, {"type": "reference", "attrs": {"id": "{target}"}}]}]}} => 201 | linker=/id
GET {root}/search?q=Partitioning&kind=journal_entry => 200 | len 1
  | /0 has {"id": "{target}", "kind": "journal_entry", "containerKind": "journal"}
GET {root}/references/to/{target} => 200 | /*/id is ["{linker}"]
GET {root}/graph?kinds=journal,journal_entry => 200 | /nodes some {"id": "{j}"} | /nodes some {"id": "{target}"}
PUT {root}/favorites/{j} {} => 204
PUT {root}/favorites/{target} {} => 204
GET {root}/favorites => 200 | len 2
POST {root}/containers/{j}/public-link {"enabled": true} => 200 | read-token=/token
nobody: GET /shared/{j}/journal/entries?readToken={read-token} => 200 | /entries len 2 | /entries/0/createdBy is ""
nobody: GET /shared/{j}/journal/entries/{target}?readToken={read-token} => 200
  | has {"createdBy": "", "title": "PostgreSQL Partitioning Decision"}
POST {own}/journals {"title": "Mine"} => 201 | mine=/id
POST {own}/containers/{mine}/public-link {"enabled": true} => 200
POST {own}/containers/{diary}/public-link {"enabled": true} => 404
POST {root}/containers/{j}/duplicate?asTemplate=true {} => 400
POST {root}/containers/{j}/duplicate {} => 201"#;
    steps.run(asked).await;
    // The Markdown ZIP export writes entries/*.md.
    let exported = steps.ask("GET {root}/containers/{j}/markdown/export").await;
    exported.check_ok();
    let mut zip = zip::ZipArchive::new(Cursor::new(exported.body)).expect("valid zip");
    let mut found = false;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).expect("zip file");
        let name = file.name().expect("zip entry name").to_lowercase();
        let is_markdown = std::path::Path::new(&name).extension() == Some("md".as_ref());
        if name.contains("/entries/") && is_markdown {
            let mut content = String::new();
            file.read_to_string(&mut content).expect("utf-8 md");
            if content.contains("# PostgreSQL Partitioning Decision") {
                assert!(content.contains("tags:"), "front matter lists tags");
                assert!(content.contains("recordedAt:"), "and the time");
                found = true;
            }
        }
    }
    assert!(found, "Markdown export must contain entries/*.md");
    ts.teardown().await;
}

#[tokio::test]
async fn journal_supports_ai_assist_and_eln_sha256_revision_sealing() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    crate::ai::set(&ts.client, &org_id, &json!({"enabled": true})).await;
    let mut steps = with_a_diary(&ts).await;
    let asked = r#"
POST {root}/journals {"title": "Wet Lab ELN", "visibility": "open"} => 201 | j=/id
POST {root}/journals/{j}/entries {"title": "Assay Run #7", "tags": ["eln"],
  "body": {says Reaction held at 37C for 45 minutes. Yield reached 94%.}} => 201 | e=/id | /updatedAt number | read-at=/updatedAt
POST {root}/ai/assist {"containerId": "{j}", "blockId": "{e}", "action": "summarize"} => 200"#;
    steps.run(asked).await;
    // A personal diary entry remains strictly excluded from AI (404, 0 extra calls).
    let before = fake.requests().len();
    assert!(before > 0);
    let asked = r#"
POST {own}/diaries/{diary}/entries {"date": "2026-06-01"} => 201 | day=/id
POST {own}/ai/assist {"containerId": "{diary}", "blockId": "{day}", "action": "summarize"} => 404"#;
    steps.run(asked).await;
    assert_eq!(fake.requests().len(), before, "diary must never hit AI");
    // An entry patched so that it has versions: one kept, sealed and verified. Its author
    // cannot counter-sign their own seal; a second editor can. The receipt names the entry.
    let asked = r#"
PATCH {root}/journals/{j}/entries/{e} {"readAt": {read-at},
  "body": {says Updated yield: 95.2% after purification.}} => 200 | /id is "{e}"
POST {root}/journals/{j}/entries/{e}/body-versions {} => 200
GET {root}/journals/{j}/entries/{e}/body-versions => 200 | v=/0/version
POST {root}/journals/{j}/entries/{e}/body-versions/{v}/seal {"note": "Signed by primary researcher"} => 201
GET {root}/journals/{j}/entries/{e}/body-versions/{v}/seal/verify => 200 | /verified is true
POST {root}/journals/{j}/entries/{e}/body-versions/{v}/seal/sign-off {"note": "Self sign"} => 403
member: POST {root}/containers/{j}/join {} => 200
member: POST {root}/journals/{j}/entries/{e}/body-versions/{v}/seal/sign-off {"note": "PI verified"} => 201
GET {root}/journals/{j}/entries/{e}/body-versions/{v}/seal/receipt => 200
  | with Journal | with Entry | with Wet Lab ELN"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn mcp_journal_tools_enforce_scopes_and_never_reach_diaries() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_diary(&ts).await;
    let asked = r#"
POST {own}/journals {"title": "Personal Notes"} => 201 | mine=/id
POST {ws}/journals {"title": "Shared Eng Log", "visibility": "open"} => 201 | j=/id
POST /users/me/api-tokens {"name": "journal-read", "scope": "read", "workspaceIds": ["{workspace}"],
  "allowPersonalSpace": true, "password": "{password}"} => 201 | reader=/token
POST /users/me/api-tokens {"name": "journal-write", "scope": "write", "workspaceIds": ["{workspace}"],
  "allowPersonalSpace": true, "password": "{password}"} => 201 | writer=/token"#;
    steps.run(asked).await;
    let reader = &ts.client_with_token(steps.named("reader"));
    let writer = &ts.client_with_token(steps.named("writer"));

    // list_journals in personal space returns ONLY the journal, never the diary, which is
    // not there for the tools of journals. A read token creates nothing.
    let own = json!({"workspaceId": steps.named("own-space")});
    let listed = called(reader, "list_journals", &own).await;
    let listed = listed.as_array().expect("journals").iter();
    let listed: Vec<&Value> = listed.map(|journal| &journal["id"]).collect();
    assert_eq!(listed, [steps.named("mine")]);
    let of_diary = steps.json(r#"{"workspaceId": "{own-space}", "journalId": "{diary}"}"#);
    let denied = refused(writer, "list_journal_entries", &of_diary).await;
    assert_eq!(denied["status"], 404);
    let with = |more: Value| {
        let mut asked = steps.json(r#"{"workspaceId": "{workspace}", "journalId": "{j}"}"#);
        for (name, value) in more.as_object().expect("members") {
            asked[name] = value.clone();
        }
        asked
    };
    let new = with(json!({"title": "Nope"}));
    let denied = refused(reader, "create_journal_entry", &new).await;
    assert_eq!(denied["status"], 403);

    // Write token creates, reads, lists, and updates (appendMarkdown) a journal entry.
    let new = with(json!({"title": "MCP Log #1", "tags": ["mcp", "release"],
        "bodyMarkdown": "Deployed candidate build."}));
    let created = called(writer, "create_journal_entry", &new).await;
    let entry = text_of(&created, "id");
    let markdown = text_of(&created, "bodyMarkdown");
    assert!(markdown.contains("Deployed candidate build."), "{created}");
    let one = with(json!({"entryId": entry}));
    let fetched = called(reader, "get_journal_entry", &one).await;
    assert_eq!(fetched["title"], "MCP Log #1");
    let more = with(json!({"entryId": entry, "appendMarkdown": "Smoke checks green."}));
    let updated = called(writer, "update_journal_entry", &more).await;
    let markdown = text_of(&updated, "bodyMarkdown");
    let both = ["Deployed candidate build.", "Smoke checks green."];
    assert!(both.iter().all(|text| markdown.contains(text)), "{updated}");
    let tagged = with(json!({"tag": "mcp"}));
    let listed = called(reader, "list_journal_entries", &tagged).await;
    assert_eq!(listed["entries"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["entries"][0]["id"], *entry);
    ts.teardown().await;
}

#[tokio::test]
async fn journal_revision_seal_requires_can_seal_revisions_entitlement() {
    let setup = Setup::local_mode().configure(on);
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {ws}/journals {"title": "Gated ELN", "visibility": "open"} => 201 | j=/id
POST {ws}/journals/{j}/entries {"title": "Run 1", "body": {says Initial data}} => 201 | e=/id
POST {ws}/journals/{j}/entries/{e}/body-versions {} => 200"#;
    steps.run(asked).await;
    let seal =
        r#"POST {ws}/journals/{j}/entries/{e}/body-versions/1/seal {"note": "Free org attempt"}"#;
    check_plan_limit(&steps.ask(seal).await, "can_seal_revisions");
    ts.teardown().await;
}

#[tokio::test]
async fn agent_and_mcp_journal_writes_respect_active_collab_editors_and_record_attribution() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {ws}/journals {"title": "Collab Lab Log", "visibility": "open"} => 201 | j=/id
POST {ws}/journals/{j}/entries {"title": "Run 1", "body": {says Initial notes}} => 201 | e=/id | /updatedAt number | read-at=/updatedAt"#;
    steps.run(asked).await;
    let mut human = Peer::connect(&ts.client, 1).await;
    human.joined(TEST_WORKSPACE_ID, steps.named("e")).await;
    let epoch_before = human.epoch;
    let unsent = human.editor().append_paragraph("human keystrokes");
    let agent = agent_writing(&ts, &ts.client).await;
    steps.person("agent", &agent);

    // The whole body is not the agent's to write while an editor is active, by either way;
    // and Markdown that is blank adds nothing.
    let asked = r#"
agent: PATCH {ws}/journals/{j}/entries/{e} {"readAt": {read-at}, "body": {says Agent overwrite}} => 409
  | /reason is "room_has_active_editors""#;
    steps.run(asked).await;
    let write = "update_journal_entry";
    let whole = steps.json(
        r#"{"workspaceId": "{workspace}", "journalId": "{j}", "entryId": "{e}",
        "readAt": {read-at}, "bodyMarkdown": "Whole replacement"}"#,
    );
    let whole = refused(&agent, write, &whole).await;
    assert_eq!(whole["reason"], "room_has_active_editors", "{whole}");
    let mut more = steps.json(
        r#"{"workspaceId": "{workspace}", "journalId": "{j}", "entryId": "{e}",
        "appendMarkdown": "   \n  "}"#,
    );
    let blank = refused(&agent, write, &more).await;
    let nothing = blank.to_string().contains("the Markdown adds nothing");
    assert!(nothing, "blank appendMarkdown must be rejected: {blank}");
    more["appendMarkdown"] = json!("Appended by **agent**");
    let appended = called(&agent, write, &more).await;
    let md = text_of(&appended, "bodyMarkdown");
    assert!(md.contains("Initial notes") && md.contains("agent"), "{md}");
    while human.step(QUIET).await {}
    assert_eq!(human.epoch, epoch_before, "collab room must not reset");
    assert!(human.editor.is_some(), "editor must remain attached");
    human.send_update(&unsent).await;
    human.text("docAck").await;
    let lines = human.lines();
    for survived in ["human keystrokes", "Appended by"] {
        let there = lines.iter().any(|line| line.contains(survived));
        assert!(there, "{survived} must survive: {lines:?}");
    }

    // A whole body written by the agent once the room is closed is the agent's version.
    human.leave().await;
    let closed = ts.app.collab().close(&ts.app, steps.named("e")).await;
    closed.expect("closed");
    let asked = r#"
GET {ws}/journals/{j}/entries/{e} => 200 | /updatedAt number | read-at=/updatedAt
agent: PATCH {ws}/journals/{j}/entries/{e} {"readAt": {read-at}, "body": {says Final agent body}} => 200
GET {ws}/journals/{j}/entries/{e}/body-versions => 200 | some {"cause": "agent", "agentTokenName": "agent"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}
