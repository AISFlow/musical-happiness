//! A wiki as an Obsidian vault and back (`exportObsidianVault`, and `importArchive` of
//! `format` `obsidian`): a page's front matter and its links by title, to a page of the
//! wiki and to none, come back as they went, in another wiki of the workspace; and a link
//! by title gets its page (`createPageFromStub`), which the pages that waited for it then
//! name.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Cursor, Read as _, Write as _};

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::api_tokens::agent_writing;
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::export::tus_patch;
use crate::rooms::Peer;

/// A wiki of the workspace called `title`, made by `client`: its identifier.
pub(crate) async fn wiki_of(client: &Client, ws: &str, title: &str) -> String {
    let made = client
        .post(
            &format!("{ws}/wikis"),
            &json!({"title": title, "visibility": "private"}),
        )
        .await;
    made.check_created();
    made.value()["id"].as_str().expect("an id").to_owned()
}

/// A page of the wiki called `title`: its identifier.
pub(crate) async fn page_of(client: &Client, ws: &str, wiki: &str, title: &str) -> String {
    let made = client
        .post(
            &format!("{ws}/wikis/{wiki}/pages"),
            &json!({"title": title}),
        )
        .await;
    made.check_created();
    made.value()["id"].as_str().expect("an id").to_owned()
}

/// Writes the body of the page or card at `path` as one paragraph of `content`.
pub(crate) async fn says(client: &Client, path: &str, content: Value) {
    let read_at = client.get(path).await.value()["updatedAt"].clone();
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": content}]});
    client
        .patch(path, &json!({"readAt": read_at, "body": body}))
        .await
        .check_ok();
}

/// A run of text, as a body holds it.
pub(crate) fn text(said: &str) -> Value {
    json!({"type": "text", "text": said})
}

/// The text entries of a ZIP, by name.
fn entries(zip: &[u8]) -> BTreeMap<String, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).expect("a ZIP");
    let mut entries = BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("an entry");
        let name = file.name().expect("a name").into_owned();
        let mut read = String::new();
        if file.read_to_string(&mut read).is_ok() {
            entries.insert(name, read);
        }
    }
    entries
}

/// The entry whose name ends with `/name` or is `name`.
fn entry<'a>(entries: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    entries
        .iter()
        .find(|(path, _)| *path == name || path.ends_with(&format!("/{name}")))
        .map_or_else(
            || panic!("{name} in {:?}", entries.keys()),
            |(_, read)| read.as_str(),
        )
}

/// Uploads the vault and imports it: the answer of `importArchive` for an `obsidian`
/// vault.
async fn import_vault(client: &Client, bytes: &[u8]) -> ApiResponse {
    let opened =
        crate::uploads::tus_create_import(client, TEST_WORKSPACE_ID, "vault.zip", bytes.len())
            .await;
    opened.check_created();
    let upload = opened.header("fvoci-upload-id");
    let sent = tus_patch(client, TEST_WORKSPACE_ID, &upload, 0, bytes).await;
    assert_eq!(sent.status, StatusCode::NO_CONTENT, "{}", sent.text());
    client
        .post(
            &format!("{TEST_WS}/archive/import"),
            &json!({"uploadId": upload, "format": "obsidian"}),
        )
        .await
}

/// The pages of the wiki by title.
async fn pages_by_title(client: &Client, wiki: &str) -> BTreeMap<String, String> {
    let tree = client.get(&format!("{TEST_WS}/wikis/{wiki}/pages")).await;
    tree.check_ok();
    tree.value()
        .as_array()
        .expect("a tree")
        .iter()
        .map(|page| {
            let title = page["title"].as_str().expect("a title").to_owned();
            (title, page["id"].as_str().expect("an id").to_owned())
        })
        .collect()
}

/// The notes of the vault the test writes: the ledger's front matter, a text quoted,
/// which YAML reads back as it was (`open: yes` no mapping, nor a `yes` a boolean), a
/// number, a truth, a day and an address as they are; the plan's links by title.
fn assert_the_vault_written(zip: &[u8]) {
    let read = entries(zip);
    let ledger_md = entry(&read, "Ledger.md");
    assert!(
        ledger_md.starts_with("---\ntitle: \"Ledger\"\n"),
        "{ledger_md}"
    );
    for line in [
        "aliases:\n  - \"Books\"",
        "  - \"work/q3\"",
        "score: 3",
        "due: 2026-01-02",
        "done: true",
        "status: \"open: yes\"",
        "site: https://example.test/a\n",
    ] {
        assert!(ledger_md.contains(line), "{line:?} in {ledger_md}");
    }
    let plan_md = entry(&read, "Plan.md");
    assert!(plan_md.contains("[[Ledger"), "{plan_md}");
    assert!(plan_md.contains("[[Missing]]"), "{plan_md}");
}

#[tokio::test]
async fn a_wiki_goes_out_as_a_vault_and_comes_back_as_it_was() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Research").await;
    let ledger = page_of(client, TEST_WS, &wiki, "Ledger").await;
    let plan = page_of(client, TEST_WS, &wiki, "Plan").await;
    let properties = format!("{TEST_WS}/wikis/{wiki}/pages/{ledger}/properties");
    let put = client
        .put(
            &properties,
            &json!({"aliases": ["Books"], "tags": ["work/q3", "idea"], "properties": [
                {"key": "score", "type": "number", "value": 3},
                {"key": "due", "type": "date", "value": "2026-01-02"},
                {"key": "done", "type": "checkbox", "value": true},
                {"key": "status", "type": "text", "value": "open: yes"},
                {"key": "site", "type": "url", "value": "https://example.test/a"},
            ]}),
        )
        .await;
    put.check_ok();
    let kept = put.value();
    says(
        client,
        &format!("{TEST_WS}/wikis/{wiki}/pages/{plan}"),
        json!([
            text("see "),
            {"type": "reference", "attrs": {"id": ledger}},
            text(" and [[Missing]]"),
        ]),
    )
    .await;

    let vault = client
        .get(&format!("{TEST_WS}/wikis/{wiki}/export-obsidian.zip"))
        .await;
    vault.check_ok();
    let saved_as = vault.header("content-disposition");
    assert!(
        saved_as.starts_with("attachment") && saved_as.contains(".zip"),
        "{saved_as}"
    );
    assert_the_vault_written(&vault.body);

    let imported = import_vault(client, &vault.body).await;
    imported.check_ok();
    let summary = imported.value();
    assert_eq!(summary["format"], "obsidian", "{summary}");
    let copy = summary["containerIds"][0]
        .as_str()
        .expect("a wiki")
        .to_owned();
    assert_ne!(copy, wiki);
    let pages = pages_by_title(client, &copy).await;
    let (copied_ledger, copied_plan) = (&pages["Ledger"], &pages["Plan"]);
    let again = client
        .get(&format!(
            "{TEST_WS}/wikis/{copy}/pages/{copied_ledger}/properties"
        ))
        .await;
    again.check_ok();
    assert_eq!(
        again.value(),
        kept,
        "the front matter comes back as it was kept"
    );
    let copied = client
        .get(&format!("{TEST_WS}/wikis/{copy}/pages/{copied_plan}"))
        .await
        .value()
        .to_string();
    assert!(
        copied.contains(copied_ledger.as_str()),
        "the link names the copy: {copied}"
    );
    assert!(
        copied.contains("[[Missing]]"),
        "the link to no page stays: {copied}"
    );
    // What is derived of the imported pages is there: their tags, and the link that waits.
    let found = client
        .post(
            &format!("{TEST_WS}/notes/query"),
            &json!({"tagPrefix": "work", "containerIds": [copy]}),
        )
        .await;
    found.check_ok();
    assert_eq!(found.value()["notes"][0]["id"], copied_ledger.as_str());
    let stub = client
        .post(
            &format!("{TEST_WS}/wikis/{copy}/pages/from-stub"),
            &json!({"title": "missing"}),
        )
        .await;
    stub.check_created();
    assert_eq!(stub.value()["linkedSources"], 1, "{}", stub.text());
    th.teardown().await;
}

#[tokio::test]
async fn a_link_by_title_gets_its_page_and_the_pages_that_waited_name_it() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Notes").await;
    let source = page_of(client, TEST_WS, &wiki, "Source").await;
    let source_path = format!("{TEST_WS}/wikis/{wiki}/pages/{source}");
    says(client, &source_path, json!([text("see [[Roadmap]] now")])).await;
    let from_stub = format!("{TEST_WS}/wikis/{wiki}/pages/from-stub");

    let made = client.post(&from_stub, &json!({"title": "Roadmap"})).await;
    made.check_created();
    let made = made.value();
    assert_eq!(
        (
            &made["created"],
            &made["resolvedStubs"],
            &made["linkedSources"]
        ),
        (&json!(true), &json!(1), &json!(1)),
        "{made}"
    );
    let roadmap = made["page"]["id"].as_str().expect("a page").to_owned();
    let named = client.get(&source_path).await.value().to_string();
    assert!(
        named.contains(&roadmap),
        "the source names the page: {named}"
    );
    assert!(!named.contains("[[Roadmap]]"), "{named}");

    // Asked again, in other letters, the page is found and nothing is made.
    let found = client.post(&from_stub, &json!({"title": "ROADMAP"})).await;
    found.check_ok();
    assert_eq!(found.value()["page"]["id"], roadmap.as_str());
    assert_eq!(found.value()["created"], false);
    // A page's other name is the page.
    let charter = page_of(client, TEST_WS, &wiki, "Charter").await;
    client
        .put(
            &format!("{TEST_WS}/wikis/{wiki}/pages/{charter}/properties"),
            &json!({"aliases": ["Mandate"]}),
        )
        .await
        .check_ok();
    let by_alias = client.post(&from_stub, &json!({"title": "mandate"})).await;
    by_alias.check_ok();
    assert_eq!(by_alias.value()["page"]["id"], charter.as_str());

    // Whoever does not read the wiki is told of nothing there.
    let refused = th
        .client2
        .post(&from_stub, &json!({"title": "Other"}))
        .await;
    assert!(!refused.status.is_success(), "{}", refused.text());
    let unread = th
        .client2
        .get(&format!("{TEST_WS}/wikis/{wiki}/export-obsidian.zip"))
        .await;
    assert!(!unread.status.is_success());
    th.teardown().await;
}

#[tokio::test]
async fn stub_flushes_open_collab_links_existing_and_respects_agent_editors() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "LiveWiki").await;
    let index = page_of(client, TEST_WS, &wiki, "Index").await;
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let from_stub = format!("{TEST_WS}/wikis/{wiki}/pages/from-stub");

    // Positional JSON arrays are refused.
    assert_eq!(
        client.post(&from_stub, &json!(["Bad", ""])).await.status,
        StatusCode::BAD_REQUEST
    );

    // Unflushed collab edit typing [[Fresh idea]] is flushed and linked immediately.
    let mut peer = Peer::connect(client, 1).await;
    peer.join(TEST_WORKSPACE_ID, &index).await;
    peer.write_acked("See [[Fresh idea]] and [[AgentTarget]]")
        .await;

    // An agent creating AgentTarget must not clobber the active editor's room.
    let agent = agent_writing(&th, client).await;
    let agent_made = agent
        .post(&from_stub, &json!({"title": "AgentTarget"}))
        .await;
    agent_made.check_created();
    assert_eq!(
        agent_made.value()["linkedSources"],
        0,
        "{}",
        agent_made.text()
    );

    // Human creating Fresh idea flushes and links immediately.
    let fresh = client
        .post(&from_stub, &json!({"title": "Fresh idea"}))
        .await;
    fresh.check_created();
    assert_eq!(fresh.value()["linkedSources"], 1, "{}", fresh.text());

    // Calling from-stub again for already-existing AgentTarget as human links the waiting stub.
    let existing = client
        .post(&from_stub, &json!({"title": "AgentTarget"}))
        .await;
    existing.check_ok();
    assert_eq!(existing.value()["created"], false);
    assert_eq!(existing.value()["linkedSources"], 1, "{}", existing.text());
    let body = client
        .get(&format!("{pages}/{index}"))
        .await
        .value()
        .to_string();
    assert!(!body.contains("[[Fresh idea]]"), "{body}");
    assert!(!body.contains("[[AgentTarget]]"), "{body}");
    th.teardown().await;
}

#[tokio::test]
async fn obsidian_import_handles_dotfiles_capitalized_keys_and_hostile_frontmatter() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("Vault/.obsidian/app.json", opts)
            .expect("start dotfile");
        zip.write_all(b"{}").expect("write dotfile");
        zip.start_file("Vault/Note.md", opts).expect("start note");
        let mut hostile =
            String::from("---\nTitle: \"Capital Title\"\nAliases: [CapAlias]\nTags: [cap/tag]\n");
        for index in 0..50_000 {
            let _ = writeln!(hostile, "k{index:05}: 1");
        }
        hostile.push_str("---\nBody text\n");
        zip.write_all(hostile.as_bytes()).expect("write note");
        zip.finish().expect("finish zip");
    }
    let imported = import_vault(&th.client, &buf.into_inner()).await;
    imported.check_ok();
    let summary = imported.value();
    assert!(
        summary["skipped"]
            .as_array()
            .expect("skipped")
            .iter()
            .any(|item| item["item"] == ".obsidian/app.json"),
        "{summary}"
    );
    let copy = summary["containerIds"][0].as_str().expect("wiki");
    let pages = pages_by_title(&th.client, copy).await;
    let note_id = pages.get("Capital Title").expect("capitalized title");
    let props = th
        .client
        .get(&format!(
            "{TEST_WS}/wikis/{copy}/pages/{note_id}/properties"
        ))
        .await
        .value();
    assert_eq!(props["aliases"], json!(["CapAlias"]));
    assert_eq!(props["tags"], json!(["cap/tag"]));
    th.teardown().await;
}
