//! A whole library as `.bib` and `.ris`: every item up to the thousand an export writes,
//! each under a key of its own that is the same whatever order the items come in, an
//! item's own key never given to another and a paper shared in the workspace before a
//! private one of the key.

use std::collections::{BTreeMap, HashSet};

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::mcp::{agent_of, called};

/// What an export writes at most.
const EXPORTED: usize = 1_000;
/// Items of one author, year and first word, without a key: one key is made of each.
const ALIKE: usize = EXPORTED - 3;

/// Runs `statement` as the server's own role.
async fn put(ts: &TestServer, statement: &str) {
    ts.app
        .store()
        .execute_unchecked(statement)
        .await
        .expect("the items are put");
}

/// Puts items past the import's bounds into the test workspace's organization: `rows` of
/// `(owner, item key, workspace, title, author, year, citekey, minute)`.
async fn seeded(ts: &TestServer, select: &str) {
    put(
        ts,
        &format!(
            "INSERT INTO library_items (org_id, owner_id, library_id, item_key, visibility, \
         workspace_id, title, authors, year, citekey, created_at, updated_at) \
         SELECT w.org_id, s.owner::uuid, 'users/1', s.item_key, \
         CASE WHEN s.shared THEN 'workspace' ELSE 'owner' END, \
         CASE WHEN s.shared THEN w.id END, s.title, \
         jsonb_build_array(jsonb_build_object('family', s.family)), s.year, s.citekey, \
         TIMESTAMPTZ '2026-01-01 00:00:00Z' + s.minute * INTERVAL '1 minute', \
         TIMESTAMPTZ '2026-01-01 00:00:00Z' + s.minute * INTERVAL '1 minute' \
         FROM workspaces AS w, ({select}) \
         AS s(owner, item_key, shared, title, family, year, citekey, minute) \
         WHERE w.id = '{TEST_WORKSPACE_ID}'"
        ),
    )
    .await;
}

/// The key of each entry of `text` by its title, and the titles in the order written.
fn keys_of_bibtex(text: &str) -> (BTreeMap<String, String>, Vec<String>) {
    entries(text, "\n}\n\n", |entry| {
        let key = entry.split_once('{')?.1.split_once(',')?.0;
        let title = entry.split_once("title = {")?.1.split_once('}')?.0;
        Some((title.to_owned(), key.to_owned()))
    })
}

fn keys_of_ris(text: &str) -> (BTreeMap<String, String>, Vec<String>) {
    let tagged = |entry: &str, tag: &str| {
        entry
            .lines()
            .find_map(|line| Some(line.strip_prefix(tag)?.trim().to_owned()))
    };
    entries(text, "ER  - \r\n\r\n", |entry| {
        Some((tagged(entry, "TI  - ")?, tagged(entry, "ID  - ")?))
    })
}

fn entries(
    text: &str,
    end: &str,
    read: impl Fn(&str) -> Option<(String, String)>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let read: Vec<(String, String)> = text
        .split_terminator(end)
        .map(|entry| read(entry).unwrap_or_else(|| panic!("no entry: {entry}")))
        .collect();
    let folded: HashSet<String> = read
        .iter()
        .map(|(_, key)| key.to_ascii_lowercase())
        .collect();
    assert_eq!(folded.len(), read.len(), "every key is one entry's");
    let order = read.iter().map(|(title, _)| title.clone()).collect();
    (read.into_iter().collect(), order)
}

async fn exported(client: &Client, asked: &str) -> String {
    let response = client
        .get(&format!("{TEST_WS}/library/export?{asked}"))
        .await;
    response.check_ok();
    response.text()
}

#[tokio::test]
async fn a_library_of_a_thousand_is_exported_whole_under_keys_that_hold() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    let bob = ts.client2.me().await.id;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, 'Kim', 2024, \
             NULL, 10 + g FROM generate_series(1, {ALIKE}) AS g \
             UNION ALL VALUES \
             ('{alice}', 'KEPT0001', false, 'Kept', 'Kim', 2024, 'kim2024graph-c', 0), \
             ('{alice}', 'PRIVATE1', false, 'Private', 'Lee', 2020, 'lee2020shared', 1), \
             ('{bob}', 'SHARED01', true, 'Shared', 'Lee', 2020, 'LEE2020shared', 5000), \
             ('{bob}', 'SECRET01', false, 'Secret', 'Kim', 2024, 'kim2024graph', 0)"
        ),
    )
    .await;

    let (keys, order) = keys_of_bibtex(&exported(&ts.client, "format=bibtex").await);
    assert_eq!(keys.len(), EXPORTED);
    assert_eq!((&*order[0], &*order[EXPORTED - 1]), ("Shared", "Kept"));
    let key = |title: &str| keys.get(title).map(String::as_str);
    assert_eq!(key("Secret"), None, "another's private paper");
    assert_eq!(key("Kept"), Some("kim2024graph-c"), "its own key");
    assert_eq!(key("Shared"), Some("LEE2020shared"), "shared goes first");
    assert_eq!(key("Private"), Some("lee2020shared-b"));
    // The first made has the key itself, then the letters but the one another's own.
    assert_eq!(key("Graph 1"), Some("kim2024graph"));
    assert_eq!(key("Graph 2"), Some("kim2024graph-b"));
    assert_eq!(key("Graph 3"), Some("kim2024graph-d"));
    // 702 keys end at `-zz`, one of which is another's own: numbers go on from there.
    assert_eq!(key("Graph 701"), Some("kim2024graph-zz"));
    assert_eq!(key("Graph 702"), Some("kim2024graph-703"));
    assert_eq!(key("Graph 997"), Some("kim2024graph-998"));

    // The same keys in the other format, and when the items come the other way round.
    let (ris, _) = keys_of_ris(&exported(&ts.client, "format=ris").await);
    assert_eq!(ris, keys);
    put(
        &ts,
        "UPDATE library_items SET updated_at = \
         TIMESTAMPTZ '2026-06-01 00:00:00Z' - (updated_at - TIMESTAMPTZ '2026-01-01 00:00:00Z')",
    )
    .await;
    let (turned, back) = keys_of_bibtex(&exported(&ts.client, "format=bibtex").await);
    assert_eq!(turned, keys);
    assert_eq!((&*back[0], &*back[EXPORTED - 1]), ("Kept", "Shared"));

    // Alone among hers, the private paper has its own key.
    let (mine, _) = keys_of_bibtex(&exported(&ts.client, "format=bibtex&scope=mine").await);
    assert_eq!(mine.len(), EXPORTED - 1);
    assert_eq!(mine["Private"], "lee2020shared");
    assert_eq!(mine["Graph 3"], keys["Graph 3"]);
    let (shared, _) = keys_of_bibtex(&exported(&ts.client2, "format=bibtex&scope=shared").await);
    assert_eq!(shared.into_keys().collect::<Vec<_>>(), ["Shared"]);

    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let asked = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex"});
    let told = called(&agent, "paper_export_bibliography", &asked).await;
    assert_eq!(
        (&told["total"], &told["truncated"]),
        (&json!(EXPORTED), &json!(true))
    );
    ts.teardown().await;
}

/// The list goes on answering by the page, and the export stops at its bound with the
/// newest.
#[tokio::test]
async fn an_export_stops_at_its_bound_and_the_list_at_its_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    let most = EXPORTED + 40;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, 'Kim', 2024, \
             NULL, g FROM generate_series(1, {most}) AS g"
        ),
    )
    .await;
    let (keys, order) = keys_of_bibtex(&exported(&ts.client, "format=bibtex").await);
    assert_eq!(keys.len(), EXPORTED);
    assert_eq!(order[0], format!("Graph {most}"));
    assert_eq!(order[EXPORTED - 1], "Graph 41");

    let page: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/items?limit=200&offset=1000"))
        .await
        .ok_json();
    assert_eq!(page["total"], json!(most));
    assert_eq!(page["items"].as_array().expect("items").len(), 40);
    let past = ts
        .client
        .get(&format!("{TEST_WS}/library/items?limit=201"))
        .await;
    assert_eq!(past.status, StatusCode::BAD_REQUEST);
    ts.teardown().await;
}
