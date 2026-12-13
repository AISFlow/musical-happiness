//! A question of the notes (`queryNotes`) and a page's front matter (`getPageProperties`,
//! `putPageProperties`): the pages of a tag and of the tags below it, kept by every rule,
//! in their order, of the wikis the asker reads and no other; what is refused at its
//! member; and a page found by another of its names (`searchReferences`).

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WS};
use crate::obsidian_vault::{page_of, wiki_of};

/// The titles of the notes a question found, and whether there were more.
fn titles(found: &Value) -> (Vec<&str>, bool) {
    let notes = found["notes"].as_array().expect("notes");
    let titles = notes
        .iter()
        .map(|note| note["title"].as_str().expect("a title"))
        .collect();
    (titles, found["truncated"].as_bool().expect("truncated"))
}

#[tokio::test]
async fn a_question_finds_the_notes_of_a_tag_by_their_properties_in_order() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Research").await;
    let other = wiki_of(client, TEST_WS, "Elsewhere").await;
    for (wiki, title, tag, score, state) in [
        (&wiki, "A", "work", 1, "closed"),
        (&wiki, "B", "Work/Q3", 5, "Open"),
        (&wiki, "C", "workshop", 9, "open"),
        (&other, "D", "work/q4", 7, "OPEN"),
    ] {
        let page = page_of(client, TEST_WS, wiki, title).await;
        let put = client
            .put(
                &format!("{TEST_WS}/wikis/{wiki}/pages/{page}/properties"),
                &json!({"tags": [tag], "properties": [
                    {"key": "Score", "type": "number", "value": score},
                    {"key": "state", "type": "text", "value": state},
                ]}),
            )
            .await;
        put.check_ok();
    }
    let ask = async |question: Value| {
        let found = client
            .post(&format!("{TEST_WS}/notes/query"), &question)
            .await;
        found.check_ok();
        found.value()
    };
    let by_score =
        ask(json!({"tagPrefix": "#WORK", "sortBy": "property:score", "sortDir": "asc"})).await;
    assert_eq!(
        titles(&by_score),
        (vec!["A", "B", "D"], false),
        "{by_score}"
    );
    let row = &by_score["notes"][1];
    assert_eq!(row["tags"], json!(["Work/Q3"]), "{row}");
    assert_eq!(row["containerTitle"], "Research", "{row}");
    let open = ask(json!({
        "tagPrefix": "work",
        "containerIds": [wiki],
        "propertyFilters": [
            {"key": "state", "op": "eq", "value": "open"},
            {"key": "score", "op": "lte", "value": 9},
        ],
        "sortBy": "title",
        "limit": 1,
    }))
    .await;
    assert_eq!(titles(&open), (vec!["B"], false), "{open}");
    let every =
        ask(json!({"propertyFilters": [{"key": "state", "op": "exists"}], "limit": 3})).await;
    assert_eq!(titles(&every).0.len(), 3);
    assert!(titles(&every).1, "a fourth waits: {every}");

    // Another member reads neither wiki: nothing is found for them.
    let theirs = th
        .client2
        .post(&format!("{TEST_WS}/notes/query"), &json!({}))
        .await;
    theirs.check_ok();
    assert_eq!(titles(&theirs.value()), (vec![], false));

    assert_refused_queries(client).await;
    th.teardown().await;
}

async fn assert_refused_queries(client: &crate::common::Client) {
    for (question, pointer, reason) in [
        (json!({"limit": -1}), "/limit", Some("out_of_range")),
        (json!({"limit": 0}), "/limit", Some("out_of_range")),
        (json!({"limit": 201}), "/limit", Some("out_of_range")),
        (
            json!({"propertyFilters": vec![json!({"key": "a", "op": "exists"}); 9]}),
            "/propertyFilters",
            Some("too_long"),
        ),
        (
            json!({"propertyFilters": [{"key": "a", "op": "gte", "value": true}]}),
            "/propertyFilters/0/value",
            Some("invalid"),
        ),
        (json!({"sortBy": "colour"}), "", None),
        (
            json!({"tagPrefix": "work\u{0000}"}),
            "/tagPrefix",
            Some("invalid_characters"),
        ),
        (
            json!({"sortBy": "property:a\u{0000}b"}),
            "/sortBy",
            Some("invalid_characters"),
        ),
        (
            json!({"propertyFilters": [{"key": "state", "op": "contains", "value": "a\u{0000}b"}]}),
            "/propertyFilters/0/value",
            Some("invalid_characters"),
        ),
        (
            json!({"propertyFilters": [{"key": "state", "op": "contains", "value": "x".repeat(501)}]}),
            "/propertyFilters/0/value",
            Some("too_long"),
        ),
        (json!(["not-an-object"]), "", None),
    ] {
        let refused = client
            .post(&format!("{TEST_WS}/notes/query"), &question)
            .await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "{question}: {}",
            refused.text()
        );
        if let Some(reason) = reason {
            assert_eq!(
                refused.value()["errors"],
                json!([{"pointer": pointer, "reason": reason}]),
                "{question}: {}",
                refused.text()
            );
        }
    }
}

#[tokio::test]
async fn a_page_is_found_by_another_of_its_names_and_its_front_matter_is_checked() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Research").await;
    let page = page_of(client, TEST_WS, &wiki, "Ledger").await;
    let properties = format!("{TEST_WS}/wikis/{wiki}/pages/{page}/properties");
    let empty = client.get(&properties).await;
    empty.check_ok();
    assert_eq!(
        empty.value(),
        json!({"aliases": [], "tags": [], "properties": []})
    );
    client
        .put(
            &properties,
            &json!({"aliases": ["Account Books"], "tags": ["#Money"]}),
        )
        .await
        .check_ok();
    let found = client
        .get(&format!("{TEST_WS}/references/search?q=books%20acc"))
        .await;
    found.check_ok();
    let found = found.value();
    let by_alias: Vec<&Value> = found
        .as_array()
        .expect("a list")
        .iter()
        .filter(|linked| linked["id"] == page.as_str())
        .collect();
    assert_eq!(by_alias.len(), 1, "{found}");
    assert_eq!(by_alias[0]["alias"], "Account Books");
    let theirs = th
        .client2
        .get(&format!("{TEST_WS}/references/search?q=books"))
        .await;
    assert!(!theirs.text().contains(&page), "{}", theirs.text());
    // PostgreSQL refuses a NUL in text: a word with one names no title and no other
    // name, and is not sent to the database.
    for q in ["a%00", "books%20acc%00ount"] {
        let nothing = client
            .get(&format!("{TEST_WS}/references/search?q={q}"))
            .await;
        nothing.check_ok();
        assert_eq!(nothing.value(), json!([]), "{q}");
    }

    assert_refused_frontmatter(client, &properties).await;
    let unread = th
        .client2
        .put(&properties, &json!({"tags": ["mine"]}))
        .await;
    assert!(!unread.status.is_success(), "{}", unread.text());
    th.teardown().await;
}

async fn assert_refused_frontmatter(client: &crate::common::Client, properties: &str) {
    for (sent, pointer, reason) in [
        (json!({"tags": ["a b"]}), "/tags/0", Some("invalid_format")),
        (
            json!({"aliases": (0..21).map(|n| format!("name {n}")).collect::<Vec<_>>()}),
            "/aliases",
            Some("too_long"),
        ),
        (
            json!({"properties": [{"key": "n", "type": "number", "value": "three"}]}),
            "/properties/0/value",
            Some("invalid_format"),
        ),
        (
            json!({"properties": [{"key": "Aliases", "type": "text", "value": "a"}]}),
            "/properties/0/key",
            Some("reserved"),
        ),
        (
            json!({"properties": [
                {"key": "Owner", "type": "text", "value": "a"},
                {"key": "owner", "type": "text", "value": "b"},
                {"key": "Created", "type": "text", "value": "c"},
            ]}),
            "/properties/2/key",
            Some("reserved"),
        ),
        (
            json!({"properties": [{"key": "a:b", "type": "text", "value": "a"}]}),
            "/properties/0/key",
            Some("invalid_characters"),
        ),
        (
            json!({"tags": ["İ".repeat(60)]}),
            "/tags/0",
            Some("too_long"),
        ),
        (json!(["not-an-object"]), "", None),
    ] {
        let refused = client.put(properties, &sent).await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "{sent}: {}",
            refused.text()
        );
        if let Some(reason) = reason {
            assert_eq!(
                refused.value()["errors"],
                json!([{"pointer": pointer, "reason": reason}]),
                "{sent}: {}",
                refused.text()
            );
        }
    }
}
