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

/// Puts items past the import's bounds into the test workspace's organization: the rows of
/// `select`, `(owner, item key, shared, title, author, year, citekey, minute)`.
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

/// An agent is told how many items there are, not how many one export writes, and that the
/// rest are left out though all it could write fits in its answer.
#[tokio::test]
async fn an_agent_is_told_of_the_items_past_the_bound_of_an_export() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    let most = EXPORTED + 5;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, g::text, 'K', 2024, \
             'k' || g, g FROM generate_series(1, {most}) AS g"
        ),
    )
    .await;
    // Short enough that a thousand of them are of the 64 KiB answered.
    put(&ts, "UPDATE library_items SET authors = NULL, year = NULL").await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let asked = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "ris"});
    let told = called(&agent, "paper_export_bibliography", &asked).await;
    let said = (&told["count"], &told["total"], &told["truncated"]);
    assert_eq!(said, (&json!(EXPORTED), &json!(most), &json!(true)));
    let (keys, order) = keys_of_ris(told["text"].as_str().expect("text"));
    assert_eq!(keys.len(), EXPORTED);
    assert_eq!((&*order[0], &*order[EXPORTED - 1]), ("1005", "6"));

    // Without the five nothing is left out.
    put(&ts, "DELETE FROM library_items WHERE title::int <= 5").await;
    let told = called(&agent, "paper_export_bibliography", &asked).await;
    let said = (&told["count"], &told["total"], &told["truncated"]);
    assert_eq!(said, (&json!(EXPORTED), &json!(EXPORTED), &json!(false)));
    ts.teardown().await;
}

/// The key of a paper shared in the workspace, or of another of her own, is not given to a
/// private one though its paper changed too long ago to be of the export: `[@key]` names it.
#[tokio::test]
async fn a_shared_paper_past_the_bound_keeps_its_key_from_the_private_ones() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    let bob = ts.client2.me().await.id;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, 'Kim', 2024, \
             'graph' || g, 100 + g FROM generate_series(1, {}) AS g \
             UNION ALL VALUES \
             ('{alice}', 'PRIVATE1', false, 'Private', 'Lee', 2020, 'lee2020shared', 5000), \
             ('{alice}', 'KEYLESS1', false, 'Attention', 'Kim', 2024, NULL, 5001), \
             ('{bob}', 'SHARED01', true, 'Shared', 'Lee', 2020, 'Lee2020Shared', 1), \
             ('{bob}', 'SHARED02', true, 'Other', 'Lee', 2020, 'lee2020shared-b', 2), \
             ('{bob}', 'SHARED03', true, 'Third', 'Kim', 2024, 'kim2024attention', 3), \
             ('{bob}', 'SECRET01', false, 'Secret', 'Lee', 2020, 'lee2020shared-d', 4), \
             ('{alice}', 'OLDER001', false, 'Older', 'Lee', 2020, 'lee2020shared-c', 5)",
            EXPORTED - 2
        ),
    )
    .await;
    for format in ["bibtex", "ris"] {
        let text = exported(&ts.client, &format!("format={format}")).await;
        let (keys, _) = if format == "ris" {
            keys_of_ris(&text)
        } else {
            keys_of_bibtex(&text)
        };
        assert_eq!(keys.len(), EXPORTED);
        assert_eq!(keys.get("Shared"), None, "past the bound");
        assert_eq!(keys["Private"], "lee2020shared-d", "another's private key");
        assert_eq!(keys["Attention"], "kim2024attention-b");
        assert_eq!(keys["Graph 1"], "graph1");
    }
    // Alone among hers, each has its own.
    let (mine, _) = keys_of_bibtex(&exported(&ts.client, "format=bibtex&scope=mine").await);
    assert_eq!(mine["Private"], "lee2020shared");
    ts.teardown().await;
}

/// Gives the items that `which` picks `count` authors of `bytes` letters each.
async fn authored(ts: &TestServer, which: &str, count: usize, bytes: usize) {
    put(
        ts,
        &format!(
            "UPDATE library_items SET authors = (SELECT jsonb_agg(jsonb_build_object('family', \
             repeat('a', {bytes}))) FROM generate_series(1, {count})) WHERE {which}"
        ),
    )
    .await;
}

/// An answer to an agent reads the metadata there is room for: what is past it is left
/// unread, though a whole export would stop at it.
#[tokio::test]
async fn an_agents_answer_reads_no_further_than_its_room() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, 'Kim', 2024, \
             'graph' || g, 100 - g FROM generate_series(1, 9) AS g"
        ),
    )
    .await;
    authored(&ts, "citekey IN ('graph4', 'graph5')", 500, 1_500).await;
    // The authors of the last are none a reader takes: to read them fails.
    put(
        &ts,
        "UPDATE library_items SET authors = '[\"x\"]' WHERE citekey = 'graph9'",
    )
    .await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let asked = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex"});
    let told = called(&agent, "paper_export_bibliography", &asked).await;
    let said = (&told["count"], &told["total"], &told["truncated"]);
    assert_eq!(said, (&json!(3), &json!(9), &json!(true)), "{told}");
    let whole = ts
        .client
        .get(&format!("{TEST_WS}/library/export?format=bibtex"))
        .await;
    assert_eq!(whole.status, StatusCode::INTERNAL_SERVER_ERROR);
    ts.teardown().await;
}

/// A library whose metadata is past what one file may be read from is refused with the
/// bound, and written once it is not.
#[tokio::test]
async fn a_library_too_heavy_for_one_file_is_refused_with_its_bound() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await.id;
    seeded(
        &ts,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, 'Kim', 2024, \
             'graph' || g, 100 - g FROM generate_series(1, 26) AS g"
        ),
    )
    .await;
    // Some 1.5 MB each: the last of them are past the 32 MiB.
    authored(&ts, "true", 500, 3_000).await;
    for format in ["bibtex", "ris"] {
        let refused = ts
            .client
            .get(&format!("{TEST_WS}/library/export?format={format}"))
            .await;
        assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
        let told = refused.text();
        assert!(told.contains("33554432"), "{told}");
    }
    authored(&ts, "citekey <> 'graph1'", 1, 10).await;
    let (keys, _) = keys_of_bibtex(&exported(&ts.client, "format=bibtex").await);
    assert_eq!(keys.len(), 26);
    ts.teardown().await;
}
