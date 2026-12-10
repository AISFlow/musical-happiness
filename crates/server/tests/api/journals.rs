//! End-to-end API integration tests for `ContainerKind::Journal` (`저널`):
//! personal & shared creation, visibility (`open`/`private`), guest isolation, multi-entry
//! chronological timeline pagination, tags, search, backlinks, knowledge graph, favorites,
//! public links, Markdown/archive export, optional AI assist, ELN SHA-256 revision sealing,
//! and MCP tools — while verifying personal `Diary` remains completely isolated.

use std::io::{Cursor, Read as _};

use fvoci_model::WorkspaceRole;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::ai::server_with;
use crate::api_tokens::agent_writing;
use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS,
};
use crate::diaries::{a_diary, text_of};
use crate::fake_anthropic::FakeAnthropic;
use crate::mcp::{called, refused};
use crate::plans::{check_plan_limit, on};
use crate::rooms::{Peer, QUIET};

fn doc(text: &str) -> Value {
    json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    })
}

async fn make_journal(client: &Client, ws: &str, body: Value) -> Value {
    let res = client.post(&format!("{ws}/journals"), &body).await;
    res.check_created();
    res.value()
}

async fn make_entry(client: &Client, ws: &str, journal_id: &str, body: Value) -> Value {
    let res = client
        .post(&format!("{ws}/journals/{journal_id}/entries"), &body)
        .await;
    res.check_created();
    res.value()
}

#[tokio::test]
async fn journals_work_in_personal_and_shared_workspaces_with_visibility_and_guest_rules() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let own_id = crate::own_space::own_workspace(&ts.client).await.id;
    let own_ws = format!("/w/{own_id}");

    // Personal space supports both Diary and Journal; shared workspace rejects Diary.
    let personal_journal =
        make_journal(&ts.client, &own_ws, json!({"title": "Personal Dev Log"})).await;
    assert_eq!(personal_journal["kind"], "journal");
    let personal_diary = a_diary(&ts.client, &own_ws).await;
    assert_ne!(personal_diary, "");
    ts.client
        .post(&format!("{ROOT_WS}/diaries"), &json!({}))
        .await
        .check_not_found();

    // Shared workspace defaults to visibility=open (team journal) and allows private.
    let open_journal =
        make_journal(&ts.client, ROOT_WS, json!({"title": "Team Lab Notebook"})).await;
    assert_eq!(open_journal["visibility"], "open");
    assert_eq!(open_journal["kind"], "journal");
    let open_id = text_of(&open_journal, "id");

    let private_journal = make_journal(
        &ts.client,
        ROOT_WS,
        json!({"title": "Draft Bench Log", "visibility": "private"}),
    )
    .await;
    assert_eq!(private_journal["visibility"], "private");
    let private_id = text_of(&private_journal, "id");

    // Regular member sees open journal, not private journal.
    let listed: Vec<Value> = ts
        .client2
        .get(&format!("{ROOT_WS}/journals"))
        .await
        .ok_json();
    let ids: Vec<&str> = listed.iter().filter_map(|j| j["id"].as_str()).collect();
    assert!(ids.contains(&open_id.as_str()));
    assert!(!ids.contains(&private_id.as_str()));

    // Guest cannot create a journal, cannot see uninvited open journals, and sees invited ones.
    let guest = ts.add_user("journal-guest").await;
    let guest_id = guest.me().await.id;
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = '{}' WHERE user_id = '{guest_id}' \
             AND workspace_id = '{ROOT_WORKSPACE_ID}'",
            WorkspaceRole::Guest.as_str()
        ))
        .await
        .expect("guest role set");
    guest
        .post(&format!("{ROOT_WS}/journals"), &json!({"title": "No"}))
        .await
        .check_forbidden();
    let guest_empty: Vec<Value> = guest.get(&format!("{ROOT_WS}/journals")).await.ok_json();
    assert_eq!(guest_empty, Vec::<Value>::new());
    guest
        .get(&format!("{ROOT_WS}/journals/{open_id}/entries"))
        .await
        .check_not_found();

    // Invite guest to private journal as viewer -> can read entries, cannot create.
    ts.client
        .post(
            &format!("{ROOT_WS}/containers/{private_id}/members"),
            &json!({"containerId": private_id, "userId": guest_id, "role": "viewer"}),
        )
        .await
        .check_ok();
    let guest_seen: Vec<Value> = guest.get(&format!("{ROOT_WS}/journals")).await.ok_json();
    assert_eq!(guest_seen.len(), 1);
    assert_eq!(guest_seen[0]["id"], private_id);
    guest
        .get(&format!("{ROOT_WS}/journals/{private_id}/entries"))
        .await
        .check_ok();
    guest
        .post(
            &format!("{ROOT_WS}/journals/{private_id}/entries"),
            &json!({"title": "Denied"}),
        )
        .await
        .check_forbidden();

    ts.teardown().await;
}

#[tokio::test]
async fn journal_multi_entry_timeline_pagination_tags_validation_and_append() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let journal = make_journal(&ts.client, ROOT_WS, json!({"title": "R&D Log"})).await;
    let jid = text_of(&journal, "id");

    // Multiple entries on the same calendar day with backdated recordedAt.
    let t1 = 1_765_000_000_000_i64;
    let t2 = 1_765_003_600_000_i64;
    let t3 = 1_765_007_200_000_i64;
    let e1 = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({"title": "Sample prep", "recordedAt": t1, "tags": ["#PCR", "pcr", "Bench 1"], "body": doc("Prep buffer")}),
    )
    .await;
    let e2 = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({"title": "Amplification", "recordedAt": t2, "tags": ["pcr", "qc"], "body": doc("35 cycles")}),
    )
    .await;
    let e3 = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({"title": "Gel readout", "recordedAt": t3, "tags": ["qc"], "body": doc("Clean band")}),
    )
    .await;

    // Keyset pagination: limit=2 returns e3, e2 then next page returns e1.
    let p1 = ts
        .client
        .get(&format!("{ROOT_WS}/journals/{jid}/entries?limit=2"))
        .await
        .value();
    assert_eq!(p1["entries"].as_array().map(Vec::len), Some(2));
    assert_eq!(p1["entries"][0]["id"], e3["id"]);
    assert_eq!(p1["entries"][1]["id"], e2["id"]);
    assert_eq!(p1["hasMore"], true);

    let next_ts = p1["nextBeforeRecordedAt"].as_i64().expect("cursor ts");
    let next_id = text_of(&p1, "nextBeforeId");
    let p2 = ts
        .client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries?limit=2&beforeRecordedAt={next_ts}&beforeId={next_id}"
        ))
        .await
        .value();
    assert_eq!(p2["entries"].as_array().map(Vec::len), Some(1));
    assert_eq!(p2["entries"][0]["id"], e1["id"]);
    assert_eq!(p2["hasMore"], false);

    // Date range & normalized tag filtering + distinct tags list.
    let by_tag = ts
        .client
        .get(&format!("{ROOT_WS}/journals/{jid}/entries?tag=%23PCR"))
        .await
        .value();
    assert_eq!(by_tag["entries"].as_array().map(Vec::len), Some(2));
    let by_window = ts
        .client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries?from={t2}&to={t2}"
        ))
        .await
        .value();
    assert_eq!(by_window["entries"].as_array().map(Vec::len), Some(1));
    assert_eq!(by_window["entries"][0]["id"], e2["id"]);

    let tags: Vec<Value> = ts
        .client
        .get(&format!("{ROOT_WS}/journals/{jid}/tags"))
        .await
        .ok_json();
    assert_eq!(tags.len(), 3);
    assert_eq!(tags[0]["count"], 2);

    assert_journal_validation_and_trash(&ts.client, &jid, &e1).await;

    ts.teardown().await;
}

async fn assert_journal_validation_and_trash(client: &Client, jid: &str, e1: &Value) {
    // Validation bounds: limit > 100, title > 300 chars, > 10 tags, tag > 40 chars, body+appendBody.
    client
        .get(&format!("{ROOT_WS}/journals/{jid}/entries?limit=101"))
        .await
        .check_bad_request();
    client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries"),
            &json!({"title": "a".repeat(301)}),
        )
        .await
        .check_bad_request();
    let eleven_tags: Vec<String> = (0..11).map(|i| format!("tag{i}")).collect();
    client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries"),
            &json!({"tags": eleven_tags}),
        )
        .await
        .check_bad_request();
    client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries"),
            &json!({"tags": ["x".repeat(41)]}),
        )
        .await
        .check_bad_request();

    let e1_id = text_of(e1, "id");
    client
        .patch(
            &format!("{ROOT_WS}/journals/{jid}/entries/{e1_id}"),
            &json!({"body": doc("A"), "appendBody": doc("B"), "readAt": e1["updatedAt"]}),
        )
        .await
        .check_bad_request();

    // Transactional appendBody + Markdown read.
    client
        .patch(
            &format!("{ROOT_WS}/journals/{jid}/entries/{e1_id}"),
            &json!({"appendBody": doc("Appended observation")}),
        )
        .await
        .check_ok();
    let md = client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries/{e1_id}?format=markdown"
        ))
        .await
        .value();
    let markdown = text_of(&md, "bodyMarkdown");
    assert!(
        markdown.contains("Prep buffer") && markdown.contains("Appended observation"),
        "appended text should appear in rendered markdown"
    );

    // Trash & restore entry.
    client
        .delete(&format!("{ROOT_WS}/journals/{jid}/entries/{e1_id}"))
        .await
        .check_no_content();
    let trashed: Vec<Value> = client
        .get(&format!("{ROOT_WS}/journals/{jid}/trash/entries"))
        .await
        .ok_json();
    assert_eq!(trashed.len(), 1, "one deleted entry expected in trash");
    assert_eq!(trashed[0]["id"], e1_id, "trashed entry id should match");
    client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries/{e1_id}/restore"),
            &json!({}),
        )
        .await
        .check_ok();
}

#[tokio::test]
async fn journal_search_backlinks_graph_favorites_public_links_and_exports() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let journal = make_journal(
        &ts.client,
        ROOT_WS,
        json!({"title": "Architecture Journal", "visibility": "open"}),
    )
    .await;
    let jid = text_of(&journal, "id");
    let target = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({
            "title": "PostgreSQL Partitioning Decision",
            "recordedAt": 1_765_100_000_000_i64,
            "tags": ["postgres"],
            "body": doc("Partition keyset benchmark results for journal timeline.")
        }),
    )
    .await;
    let target_id = text_of(&target, "id");

    // Second entry referencing target via [[reference]] node.
    let linker = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({
            "title": "Follow-up benchmark",
            "recordedAt": 1_765_200_000_000_i64,
            "body": {
                "type": "doc",
                "content": [{
                    "type": "paragraph",
                    "content": [
                        {"type": "text", "text": "See "},
                        {"type": "reference", "attrs": {"id": target_id}}
                    ]
                }]
            }
        }),
    )
    .await;
    let linker_id = text_of(&linker, "id");

    // Search (Cmd+K) finds journal entry under kind=journal_entry.
    let hits: Vec<Value> = ts
        .client
        .get(&format!(
            "{ROOT_WS}/search?q=Partitioning&kind=journal_entry"
        ))
        .await
        .ok_json();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["id"], target_id);
    assert_eq!(hits[0]["kind"], "journal_entry");
    assert_eq!(hits[0]["containerKind"], "journal");

    // Backlinks & knowledge graph include journals and journal_entry nodes.
    let refs: Vec<Value> = ts
        .client
        .get(&format!("{ROOT_WS}/references/to/{target_id}"))
        .await
        .ok_json();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["id"], linker_id);

    let graph = ts
        .client
        .get(&format!("{ROOT_WS}/graph?kinds=journal,journal_entry"))
        .await
        .value();
    let node_ids: Vec<&str> = graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["id"].as_str())
        .collect();
    assert!(node_ids.contains(&jid.as_str()));
    assert!(node_ids.contains(&target_id.as_str()));

    // Favorites support both journal container and journal_entry item.
    ts.client
        .put(&format!("{ROOT_WS}/favorites/{jid}"), &json!({}))
        .await
        .check_no_content();
    ts.client
        .put(&format!("{ROOT_WS}/favorites/{target_id}"), &json!({}))
        .await
        .check_no_content();
    let favs: Vec<Value> = ts
        .client
        .get(&format!("{ROOT_WS}/favorites"))
        .await
        .ok_json();
    assert_eq!(favs.len(), 2);

    assert_public_links_and_markdown_export(&ts, &jid, &target_id).await;

    ts.teardown().await;
}

async fn assert_public_links_and_markdown_export(
    ts: &crate::common::TestServer,
    jid: &str,
    target_id: &str,
) {
    // Public read-only link on shared journal works anonymously and hides people.
    let link = ts
        .client
        .post(
            &format!("{ROOT_WS}/containers/{jid}/public-link"),
            &json!({"enabled": true}),
        )
        .await
        .value();
    let token = text_of(&link, "token");
    let anon = ts.anonymous();
    let shared_page = anon
        .get(&format!("/shared/{jid}/journal/entries?readToken={token}"))
        .await
        .value();
    assert_eq!(
        shared_page["entries"].as_array().map(Vec::len),
        Some(2),
        "shared journal should list both entries"
    );
    assert_eq!(
        shared_page["entries"][0]["createdBy"], "",
        "shared list should redact author ids"
    );

    let shared_one = anon
        .get(&format!(
            "/shared/{jid}/journal/entries/{target_id}?readToken={token}"
        ))
        .await
        .value();
    assert_eq!(
        shared_one["createdBy"], "",
        "shared entry should redact author id"
    );
    assert_eq!(
        shared_one["title"], "PostgreSQL Partitioning Decision",
        "shared entry title should match"
    );

    // Personal-space journal allows opting into a read-only public link, while personal diary rejects it.
    let own_id = crate::own_space::own_workspace(&ts.client).await.id;
    let own_ws = format!("/w/{own_id}");
    let own_journal = make_journal(&ts.client, &own_ws, json!({"title": "Mine"})).await;
    let personal_journal_id = text_of(&own_journal, "id");
    ts.client
        .post(
            &format!("{own_ws}/containers/{personal_journal_id}/public-link"),
            &json!({"enabled": true}),
        )
        .await
        .check_ok();
    let own_diary = a_diary(&ts.client, &own_ws).await;
    let own_diary_id = own_diary.rsplit('/').next().expect("diary id");
    ts.client
        .post(
            &format!("{own_ws}/containers/{own_diary_id}/public-link"),
            &json!({"enabled": true}),
        )
        .await
        .check_not_found();

    // Duplication works (templates rejected); Markdown ZIP export writes entries/*.md.
    ts.client
        .post(
            &format!("{ROOT_WS}/containers/{jid}/duplicate?asTemplate=true"),
            &json!({}),
        )
        .await
        .check_bad_request();
    ts.client
        .post(&format!("{ROOT_WS}/containers/{jid}/duplicate"), &json!({}))
        .await
        .check_created();

    let md_zip = ts
        .client
        .get(&format!("{ROOT_WS}/containers/{jid}/markdown/export"))
        .await;
    md_zip.check_ok();
    let mut zip = zip::ZipArchive::new(Cursor::new(md_zip.body)).expect("valid zip");
    let mut found_entry_md = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("zip file");
        let name = f.name().expect("zip entry name").into_owned();
        let is_md = std::path::Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        if name.contains("/entries/") && is_md {
            let mut content = String::new();
            f.read_to_string(&mut content).expect("utf-8 md");
            if content.contains("# PostgreSQL Partitioning Decision") {
                assert!(content.contains("tags:"), "front matter should list tags");
                assert!(
                    content.contains("recordedAt:"),
                    "front matter should include recordedAt"
                );
                found_entry_md = true;
            }
        }
    }
    assert!(found_entry_md, "Markdown export must contain entries/*.md");
}

#[tokio::test]
async fn journal_supports_ai_assist_and_eln_sha256_revision_sealing() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    crate::ai::set(&ts.client, &org_id, &json!({"enabled": true})).await;

    let journal = make_journal(
        &ts.client,
        ROOT_WS,
        json!({"title": "Wet Lab ELN", "visibility": "open"}),
    )
    .await;
    let jid = text_of(&journal, "id");
    let entry = make_entry(
        &ts.client,
        ROOT_WS,
        &jid,
        json!({
            "title": "Assay Run #7",
            "tags": ["eln"],
            "body": doc("Reaction held at 37C for 45 minutes. Yield reached 94%.")
        }),
    )
    .await;
    let eid = text_of(&entry, "id");

    // AI assist works on shared-workspace journal entry.
    let ai = ts
        .client
        .post(
            &format!("{ROOT_WS}/ai/assist"),
            &json!({"containerId": jid, "blockId": eid, "action": "summarize"}),
        )
        .await;
    ai.check_ok();
    assert!(!fake.requests().is_empty());

    // Personal diary entry remains strictly excluded from AI (404 / ai_disabled, 0 extra calls).
    let before = fake.requests().len();
    let own_id = crate::own_space::own_workspace(&ts.client).await.id;
    let own_ws = format!("/w/{own_id}");
    let diary = a_diary(&ts.client, &own_ws).await;
    let diary_entry = ts
        .client
        .post(&format!("{diary}/entries"), &json!({"date": "2026-06-01"}))
        .await
        .value();
    let diary_id = diary.rsplit('/').next().expect("diary id");
    ts.client
        .post(
            &format!("{own_ws}/ai/assist"),
            &json!({"containerId": diary_id, "blockId": text_of(&diary_entry, "id"), "action": "summarize"}),
        )
        .await
        .check_not_found();
    assert_eq!(fake.requests().len(), before, "diary must never hit AI");

    assert_journal_eln_seal_flow(&ts, &jid, &eid, &entry).await;

    ts.teardown().await;
}

async fn assert_journal_eln_seal_flow(
    ts: &crate::common::TestServer,
    jid: &str,
    eid: &str,
    entry: &Value,
) {
    // Patch entry body so versions exist, keep version, seal, verify, counter-sign, receipt.
    let v2 = ts
        .client
        .patch(
            &format!("{ROOT_WS}/journals/{jid}/entries/{eid}"),
            &json!({"readAt": entry["updatedAt"], "body": doc("Updated yield: 95.2% after purification.")}),
        )
        .await
        .value();
    ts.client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions"),
            &json!({}),
        )
        .await
        .check_ok();
    let versions: Vec<Value> = ts
        .client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions"
        ))
        .await
        .ok_json();
    assert_ne!(versions, Vec::<Value>::new(), "body versions should exist");
    let latest_v = versions[0]["version"].as_i64().expect("version");

    let seal = ts
        .client
        .post(
            &format!("{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions/{latest_v}/seal"),
            &json!({"note": "Signed by primary researcher"}),
        )
        .await;
    seal.check_created();
    let verify = ts
        .client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions/{latest_v}/seal/verify"
        ))
        .await
        .value();
    assert_eq!(verify["verified"], true, "seal digest should verify");

    // Same author cannot counter-sign own seal; second editor can.
    ts.client
        .post(
            &format!(
                "{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions/{latest_v}/seal/sign-off"
            ),
            &json!({"note": "Self sign"}),
        )
        .await
        .check_forbidden();
    ts.client2
        .post(&format!("{ROOT_WS}/containers/{jid}/join"), &json!({}))
        .await
        .check_ok();
    ts.client2
        .post(
            &format!(
                "{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions/{latest_v}/seal/sign-off"
            ),
            &json!({"note": "PI verified"}),
        )
        .await
        .check_created();

    let receipt = ts
        .client
        .get(&format!(
            "{ROOT_WS}/journals/{jid}/entries/{eid}/body-versions/{latest_v}/seal/receipt"
        ))
        .await;
    receipt.check_ok();
    let html = receipt.text();
    assert!(
        html.contains("Journal") && html.contains("Entry") && html.contains("Wet Lab ELN"),
        "ELN receipt should identify journal entry"
    );
    assert_ne!(
        v2["id"].as_str().unwrap_or_default(),
        "",
        "patched entry should keep id"
    );
}

#[tokio::test]
async fn mcp_journal_tools_enforce_scopes_and_never_reach_diaries() {
    let ts = Setup::native().start().await.init_basic().await;
    let own_id = crate::own_space::own_workspace(&ts.client).await.id;
    let own_ws = format!("/w/{own_id}");

    // Seed both a Diary and a Journal in personal space, plus a Journal in shared TEST_WORKSPACE_ID.
    let diary_path = a_diary(&ts.client, &own_ws).await;
    let diary_id = diary_path.rsplit('/').next().expect("diary id");
    let personal_journal =
        make_journal(&ts.client, &own_ws, json!({"title": "Personal Notes"})).await;
    let personal_jid = text_of(&personal_journal, "id");
    let shared_journal = make_journal(
        &ts.client,
        &format!("/w/{TEST_WORKSPACE_ID}"),
        json!({"title": "Shared Eng Log", "visibility": "open"}),
    )
    .await;
    let shared_jid = text_of(&shared_journal, "id");

    // Issue Read and Write tokens with allowPersonalSpace=true.
    let issue = async |scope: &str| {
        let res = ts
            .client
            .post(
                "/users/me/api-tokens",
                &json!({
                    "name": format!("journal-{scope}"),
                    "scope": scope,
                    "workspaceIds": [TEST_WORKSPACE_ID],
                    "allowPersonalSpace": true,
                    "password": PASSWORD
                }),
            )
            .await;
        res.check_created();
        Client::new(&ts.base_url, &text_of(&res.value(), "token"))
    };
    let reader = issue("read").await;
    let writer = issue("write").await;

    // list_journals in personal space returns ONLY the journal, never the diary!
    let listed_personal = called(&reader, "list_journals", &json!({"workspaceId": own_id})).await;
    let p_ids: Vec<&str> = listed_personal
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|j| j["id"].as_str())
        .collect();
    assert_eq!(p_ids, vec![personal_jid.as_str()]);
    assert!(!p_ids.contains(&diary_id));

    // Trying to read/create on diary_id via journal MCP tools returns 404 (not found).
    let diary_denied = refused(
        &writer,
        "list_journal_entries",
        &json!({"workspaceId": own_id, "journalId": diary_id}),
    )
    .await;
    assert_eq!(diary_denied["status"], StatusCode::NOT_FOUND.as_u16());

    // Read token cannot call create_journal_entry.
    let scope_denied = refused(
        &reader,
        "create_journal_entry",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "journalId": shared_jid, "title": "Nope"}),
    )
    .await;
    assert_eq!(scope_denied["status"], StatusCode::FORBIDDEN.as_u16());

    // Write token creates, reads, lists, and updates (appendMarkdown) a journal entry.
    assert_mcp_journal_roundtrip(&reader, &writer, &shared_jid).await;
    ts.teardown().await;
}

async fn assert_mcp_journal_roundtrip(reader: &Client, writer: &Client, shared_jid: &str) {
    let created = called(
        writer,
        "create_journal_entry",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "journalId": shared_jid,
            "title": "MCP Log #1",
            "tags": ["mcp", "release"],
            "bodyMarkdown": "Deployed candidate build."
        }),
    )
    .await;
    let entry_id = text_of(&created, "id");
    assert!(
        text_of(&created, "bodyMarkdown").contains("Deployed candidate build."),
        "created MCP entry should return markdown body"
    );

    let fetched = called(
        reader,
        "get_journal_entry",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "journalId": shared_jid, "entryId": entry_id}),
    )
    .await;
    assert_eq!(fetched["title"], "MCP Log #1", "fetched title should match");

    let updated = called(
        writer,
        "update_journal_entry",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "journalId": shared_jid,
            "entryId": entry_id,
            "appendMarkdown": "Smoke checks green."
        }),
    )
    .await;
    let updated_md = text_of(&updated, "bodyMarkdown");
    assert!(
        updated_md.contains("Deployed candidate build.")
            && updated_md.contains("Smoke checks green."),
        "appendMarkdown should preserve prior content and append new content"
    );

    let entries = called(
        reader,
        "list_journal_entries",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "journalId": shared_jid, "tag": "mcp"}),
    )
    .await;
    assert_eq!(
        entries["entries"].as_array().map(Vec::len),
        Some(1),
        "tag filter should return one matching entry"
    );
    assert_eq!(
        entries["entries"][0]["id"], entry_id,
        "filtered entry id should match"
    );
}

#[tokio::test]
async fn journal_revision_seal_requires_can_seal_revisions_entitlement() {
    let ts = Setup::local_mode()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let journal = make_journal(
        &ts.client,
        TEST_WS,
        json!({"title": "Gated ELN", "visibility": "open"}),
    )
    .await;
    let jid = text_of(&journal, "id");
    let entry = make_entry(
        &ts.client,
        TEST_WS,
        &jid,
        json!({"title": "Run 1", "body": doc("Initial data")}),
    )
    .await;
    let eid = text_of(&entry, "id");
    ts.client
        .post(
            &format!("{TEST_WS}/journals/{jid}/entries/{eid}/body-versions"),
            &json!({}),
        )
        .await
        .check_ok();
    let res = ts
        .client
        .post(
            &format!("{TEST_WS}/journals/{jid}/entries/{eid}/body-versions/1/seal"),
            &json!({"note": "Free org attempt"}),
        )
        .await;
    check_plan_limit(&res, "can_seal_revisions");
    ts.teardown().await;
}

async fn check_active_editor_refusals(agent: &Client, jid: &str, eid: &str, read_at: i64) {
    let http_whole = agent
        .patch(
            &format!("{TEST_WS}/journals/{jid}/entries/{eid}"),
            &json!({"readAt": read_at, "body": doc("Agent overwrite")}),
        )
        .await;
    assert_eq!(
        http_whole.status,
        StatusCode::CONFLICT,
        "agent whole-body PATCH must fail with 409 while an editor is active: {http_whole:?}"
    );
    assert_eq!(
        http_whole.value()["reason"],
        "room_has_active_editors",
        "409 conflict reason must name active editors"
    );

    let mcp_whole = refused(
        agent,
        "update_journal_entry",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "journalId": jid,
            "entryId": eid,
            "readAt": read_at,
            "bodyMarkdown": "Whole replacement"
        }),
    )
    .await;
    assert_eq!(
        mcp_whole["reason"], "room_has_active_editors",
        "{mcp_whole}"
    );

    let mcp_blank = refused(
        agent,
        "update_journal_entry",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "journalId": jid,
            "entryId": eid,
            "appendMarkdown": "   \n  "
        }),
    )
    .await;
    assert!(
        mcp_blank.to_string().contains("the Markdown adds nothing"),
        "blank appendMarkdown must be rejected: {mcp_blank}"
    );
}

#[tokio::test]
async fn agent_and_mcp_journal_writes_respect_active_collab_editors_and_record_attribution() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let journal = make_journal(
        &ts.client,
        TEST_WS,
        json!({"title": "Collab Lab Log", "visibility": "open"}),
    )
    .await;
    let jid = text_of(&journal, "id");
    let entry = make_entry(
        &ts.client,
        TEST_WS,
        &jid,
        json!({"title": "Run 1", "body": doc("Initial notes")}),
    )
    .await;
    let eid = text_of(&entry, "id");
    let read_at = entry["updatedAt"].as_i64().expect("updatedAt");

    let mut human = Peer::connect(&ts.client, 1).await;
    human.joined(TEST_WORKSPACE_ID, &eid).await;
    let epoch_before = human.epoch;
    let unsent = human.editor().append_paragraph("human keystrokes");
    let agent = agent_writing(&ts, &ts.client).await;

    check_active_editor_refusals(&agent, &jid, &eid, read_at).await;

    let appended = called(
        &agent,
        "update_journal_entry",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "journalId": jid,
            "entryId": eid,
            "appendMarkdown": "Appended by **agent**"
        }),
    )
    .await;
    let md = text_of(&appended, "bodyMarkdown");
    assert!(md.contains("Initial notes") && md.contains("agent"), "{md}");
    while human.step(QUIET).await {}
    assert_eq!(human.epoch, epoch_before, "collab room must not reset");
    assert!(human.editor.is_some(), "editor must remain attached");
    human.send_update(&unsent).await;
    human.text("docAck").await;
    let lines = human.lines();
    assert!(
        lines.iter().any(|l| l.contains("human keystrokes"))
            && lines.iter().any(|l| l.contains("Appended by")),
        "human unsent edits and agent CRDT append must both survive: {lines:?}"
    );

    human.leave().await;
    ts.app.collab().close(&ts.app, &eid).await.expect("closed");
    let latest: Value = ts
        .client
        .get(&format!("{TEST_WS}/journals/{jid}/entries/{eid}"))
        .await
        .ok_json();
    agent
        .patch(
            &format!("{TEST_WS}/journals/{jid}/entries/{eid}"),
            &json!({"readAt": latest["updatedAt"], "body": doc("Final agent body")}),
        )
        .await
        .check_ok();
    let versions: Vec<Value> = ts
        .client
        .get(&format!(
            "{TEST_WS}/journals/{jid}/entries/{eid}/body-versions"
        ))
        .await
        .ok_json();
    assert!(
        versions
            .iter()
            .any(|v| v["cause"] == "agent" && v["agentTokenName"] == "agent"),
        "agent whole-body PATCH must attribute body_version to agent: {versions:?}"
    );
    ts.teardown().await;
}
