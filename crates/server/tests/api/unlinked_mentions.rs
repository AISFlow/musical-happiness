//! What says a note's name without linking it (`getUnlinkedMentions`), and the mention
//! made a link (`linkUnlinkedMention`): the pages and cards the asker reads that say the
//! title or another name of the note, whatever the case of its letters, and do not name
//! it already; none of a diary, whatever it says; and the mention linked as the editor of
//! the page that says it writes, once.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WS};
use crate::diaries::{a_diary, in_a_space, text_of, write_body, written};
use crate::obsidian_vault::{page_of, says, text, wiki_of};
use crate::references_to::card_of;

/// The sources of the mentions of the block, sorted, with the term each said.
async fn mentions_of(client: &Client, ws: &str, block: &str) -> Vec<(String, String)> {
    let found = client
        .get(&format!("{ws}/blocks/{block}/unlinked-mentions"))
        .await;
    found.check_ok();
    let mut found: Vec<(String, String)> = found
        .value()
        .as_array()
        .expect("a list")
        .iter()
        .map(|mention| {
            (
                text_of(mention, "sourceId"),
                text_of(mention, "matchedTerm"),
            )
        })
        .collect();
    found.sort();
    found
}

#[tokio::test]
async fn a_note_is_told_what_says_its_names_and_a_mention_is_linked_once() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Research").await;
    let ledger = page_of(client, TEST_WS, &wiki, "Ledger").await;
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    client
        .put(
            &format!("{pages}/{ledger}/properties"),
            &json!({"aliases": ["Account Books"]}),
        )
        .await
        .check_ok();
    let saying = page_of(client, TEST_WS, &wiki, "Saying").await;
    says(
        client,
        &format!("{pages}/{saying}"),
        json!([text("the LEDGER is due")]),
    )
    .await;
    let other_name = page_of(client, TEST_WS, &wiki, "Other name").await;
    says(
        client,
        &format!("{pages}/{other_name}"),
        json!([text("my account books")]),
    )
    .await;
    let linked = page_of(client, TEST_WS, &wiki, "Linked").await;
    says(
        client,
        &format!("{pages}/{linked}"),
        json!([text("the ledger "), {"type": "reference", "attrs": {"id": ledger}}]),
    )
    .await;
    let silent = page_of(client, TEST_WS, &wiki, "Silent").await;
    says(
        client,
        &format!("{pages}/{silent}"),
        json!([text("ledgers? no: ledgerless")]),
    )
    .await;
    let board = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Tasks", "visibility": "private"}),
        )
        .await;
    board.check_created();
    let board = text_of(&board.value(), "id");
    let card = card_of(client, TEST_WS, &board, "Close").await;
    says(
        client,
        &format!("{TEST_WS}/cards/{card}"),
        json!([text("close the Ledger")]),
    )
    .await;

    let mut expected = vec![
        (saying.clone(), "Ledger".to_owned()),
        (other_name.clone(), "Account Books".to_owned()),
        (card.clone(), "Ledger".to_owned()),
    ];
    expected.sort();
    assert_eq!(mentions_of(client, TEST_WS, &ledger).await, expected);

    let link = format!("{TEST_WS}/blocks/{ledger}/unlinked-mentions/link");
    let made = client
        .post(&link, &json!({"sourceId": saying, "term": "Ledger"}))
        .await;
    made.check_ok();
    assert_eq!(made.value()["id"], saying.as_str());
    let body = client
        .get(&format!("{pages}/{saying}"))
        .await
        .value()
        .to_string();
    assert!(body.contains(&ledger), "the page names the note: {body}");
    assert!(body.contains(" is due"), "and says the rest: {body}");
    let again = client
        .post(&link, &json!({"sourceId": saying, "term": "Ledger"}))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text());
    assert!(
        !mentions_of(client, TEST_WS, &ledger)
            .await
            .iter()
            .any(|(source, _)| *source == saying),
        "a linked mention is no mention"
    );

    // The second member reads neither the wiki nor the board.
    let theirs = th
        .client2
        .get(&format!("{TEST_WS}/blocks/{ledger}/unlinked-mentions"))
        .await;
    assert!(!theirs.status.is_success(), "{}", theirs.text());
    let refused = th
        .client2
        .post(
            &link,
            &json!({"sourceId": other_name, "term": "Account Books"}),
        )
        .await;
    assert!(!refused.status.is_success(), "{}", refused.text());
    th.teardown().await;
}

#[tokio::test]
async fn a_diary_says_nothing_to_a_note_and_is_found_by_no_question() {
    let (th, ws) = in_a_space().await;
    let client = &th.client;
    let wiki = wiki_of(client, &ws, "Mine").await;
    let ledger = page_of(client, &ws, &wiki, "Ledger").await;
    client
        .put(
            &format!("{ws}/wikis/{wiki}/pages/{ledger}/properties"),
            &json!({"aliases": ["Secret Books"], "tags": ["private"]}),
        )
        .await
        .check_ok();
    let diary = a_diary(client, &ws).await;
    let made = written(client, &diary, &json!({"date": "2024-03-01"})).await;
    let entry_id = text_of(&made, "id");
    let entry = format!("{diary}/entries/{entry_id}");
    let said = "ledger, secret books and [[Roadmap]] #private";
    write_body(client, &entry, &made, said).await;

    assert!(
        mentions_of(client, &ws, &ledger).await.is_empty(),
        "a diary mentions nothing"
    );
    let of_entry = client
        .get(&format!("{ws}/blocks/{entry_id}/unlinked-mentions"))
        .await;
    assert_eq!(
        of_entry.status,
        StatusCode::NOT_FOUND,
        "{}",
        of_entry.text()
    );
    let link = client
        .post(
            &format!("{ws}/blocks/{ledger}/unlinked-mentions/link"),
            &json!({"sourceId": entry_id, "term": "ledger"}),
        )
        .await;
    assert!(!link.status.is_success(), "{}", link.text());

    let mut told: Vec<Value> = Vec::new();
    let found = client
        .post(
            &format!("{ws}/notes/query"),
            &json!({"tagPrefix": "private"}),
        )
        .await;
    found.check_ok();
    assert_eq!(found.value()["notes"].as_array().map(Vec::len), Some(1));
    told.push(found.value());
    for q in ["ledger", "secret", "books"] {
        let searched = client.get(&format!("{ws}/references/search?q={q}")).await;
        searched.check_ok();
        told.push(searched.value());
    }
    let stub = client
        .post(
            &format!("{ws}/wikis/{wiki}/pages/from-stub"),
            &json!({"title": "Roadmap"}),
        )
        .await;
    stub.check_created();
    assert_eq!(stub.value()["linkedSources"], 0, "{}", stub.text());
    told.push(stub.value());
    for answer in &told {
        assert!(
            !answer.to_string().contains(&entry_id),
            "the diary is told of: {answer}"
        );
    }
    let kept = client.get(&entry).await.value().to_string();
    assert!(!kept.contains(&ledger), "the diary names no note: {kept}");
    assert!(
        kept.contains("[[Roadmap]]"),
        "the diary is not written to: {kept}"
    );
    th.teardown().await;
}

#[tokio::test]
async fn a_note_is_told_of_fifty_mentions_at_most() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let wiki = wiki_of(client, TEST_WS, "Research").await;
    let ledger = page_of(client, TEST_WS, &wiki, "Ledger").await;
    let board = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Tasks", "visibility": "private"}),
        )
        .await;
    board.check_created();
    let board = text_of(&board.value(), "id");
    let nodes: Vec<Value> = (0..55)
        .map(|n| {
            json!({"id": format!("n{n}"), "type": "text", "x": 0, "y": 0, "width": 1,
                   "height": 1, "text": format!("# Task {n}\n\nclose the ledger")})
        })
        .collect();
    let made = client
        .post(
            &format!("{TEST_WS}/boards/{board}/import-canvas"),
            &json!({"nodes": nodes}),
        )
        .await;
    made.check_ok();
    assert_eq!(
        made.value()["createdCardIds"].as_array().map(Vec::len),
        Some(55)
    );
    assert_eq!(mentions_of(client, TEST_WS, &ledger).await.len(), 50);
    th.teardown().await;
}
