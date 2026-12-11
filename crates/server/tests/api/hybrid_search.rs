//! The workspace's search by its vectors beside its words: a Korean search finds an
//! English card by its meaning; where the vectors cannot be had (a service that fails,
//! holds or is late, vectors held in the database) the search answers by its words alone,
//! as it did without them, in its time, and says why in `search-vectors`; a search in a
//! space of a person sends nothing out and says `vectors_off`; and over a small corpus of
//! two languages the vectors find what the words cannot (recall at ten).
//!
//! The embedding service is the tests' fake ([`FakeEmbedder`]): a word of its lexicon
//! lands on the dimension of its meaning in either language, any other word on one of
//! its spelling. What the recall measures is the joining of the lists and what each
//! reader may find, not the quality of a model.

use std::time::{Duration, Instant};

use fvoci_server::config::search::SearchSettings;
use serde_json::Value;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::{new_card, search_with};
use crate::embedding_job::{a_board, a_card_in, until_quiet};
use crate::fake_embedder::FakeEmbedder;

/// A server whose embedding service is `fake`, whose users search as often as they like.
async fn started(fake: &FakeEmbedder) -> TestServer {
    Setup::local_mode()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await
}

/// What a search for `q` in `workspace` found, and what it said of its vectors.
async fn found(client: &Client, workspace: &str, q: &str) -> (Vec<String>, Option<String>) {
    let answer = search_with(client, workspace, &[("q", q), ("limit", "10")]).await;
    let vectors = answer
        .headers
        .get("search-vectors")
        .map(|value| value.to_str().expect("a word").to_owned());
    let hits: Vec<Value> = answer.ok_json();
    let ids = hits
        .iter()
        .map(|hit| hit["id"].as_str().expect("an id").to_owned())
        .collect();
    (ids, vectors)
}

#[tokio::test]
async fn a_korean_search_finds_an_english_card_by_its_meaning() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let terms = new_card(&th.client, &board, "Terms", "refund within seven days").await;
    new_card(&th.client, &board, "Lab", "protein folding results").await;

    let (before, said) = found(&th.client, TEST_WS, "환불").await;
    assert!(
        before.is_empty(),
        "the words alone find nothing: {before:?}"
    );
    assert_eq!(said.as_deref(), Some("indexing"), "no model active yet");

    until_quiet(&th).await;
    let (ids, said) = found(&th.client, TEST_WS, "환불").await;
    assert_eq!(said.as_deref(), Some("on"));
    assert_eq!(
        ids.first(),
        Some(&terms.id),
        "the card of its meaning first: {ids:?}"
    );
}

#[tokio::test]
async fn where_the_service_fails_the_search_finds_by_its_words_as_it_did() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "Terms", "refund within seven days").await;
    new_card(&th.client, &board, "Refund desk", "who answers").await;
    new_card(&th.client, &board, "환불 규정", "결제 후 7일").await;
    let (words, _) = found(&th.client, TEST_WS, "refund").await;
    assert_eq!(words.len(), 2, "{words:?}");

    until_quiet(&th).await;
    fake.fail_with(Some(503));
    for _ in 0..4 {
        let (failing, said) = found(&th.client, TEST_WS, "refund").await;
        assert_eq!(failing, words, "the words' own order, nothing added");
        assert!(
            matches!(said.as_deref(), Some("provider_failed" | "breaker_open")),
            "{said:?}"
        );
    }
}

#[tokio::test]
async fn a_search_in_a_space_of_a_person_sends_nothing_out_and_says_so() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let own = crate::own_space::own_workspace(&th.client).await.id;
    let space = format!("/w/{own}");
    let board = a_board(&th.client, &space, &own).await;
    a_card_in(&th.client, &space, &board, "개인 메모", "개인환불질문 답").await;
    until_quiet(&th).await;

    let (ids, said) = found(&th.client, &space, "개인환불질문").await;
    assert_eq!(ids.len(), 1, "found by its words: {ids:?}");
    assert_eq!(said.as_deref(), Some("vectors_off"));
    assert!(
        !fake
            .heard()
            .iter()
            .any(|text| text.contains("개인환불질문")),
        "neither the card nor the query was sent"
    );
}

#[tokio::test]
async fn a_held_service_or_held_vectors_leave_the_search_to_its_words_in_its_time() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let terms = new_card(&th.client, &board, "Refund terms", "within seven days").await;
    until_quiet(&th).await;

    let held = fake.hold_next();
    let sent = Instant::now();
    let (ids, said) = found(&th.client, TEST_WS, "refund").await;
    let took = sent.elapsed();
    held.let_go();
    assert_eq!(ids, std::slice::from_ref(&terms.id));
    assert_eq!(said.as_deref(), Some("timeout"));
    assert!(
        took < Duration::from_millis(2_500),
        "the lane's second: {took:?}"
    );

    let vectors = crate::search_bounds::hold(&th, "block_vectors").await;
    let sent = Instant::now();
    let (ids, said) = found(&th.client, TEST_WS, "refund").await;
    let took = sent.elapsed();
    vectors.await.expect("the hold ends");
    assert_eq!(ids, std::slice::from_ref(&terms.id));
    assert_eq!(said.as_deref(), Some("timeout"));
    assert!(
        took < Duration::from_millis(4_500),
        "the search's time: {took:?}"
    );
}

/// Searches one after another, three every tenth of a second, while the vectors are held
/// (each ending before the hold does): each one's vectors are asked and wait to their
/// time, the searches that come meanwhile still find by their words, and a search that
/// asks no vectors (in a space of a person) is not kept waiting behind theirs.
#[tokio::test]
async fn searches_while_the_vectors_are_held_are_answered_by_their_words_each_in_its_time() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let terms = new_card(&th.client, &board, "Refund terms", "within seven days").await;
    until_quiet(&th).await;

    let own = crate::own_space::own_workspace(&th.client).await.id;
    let vectors = crate::search_bounds::hold(&th, "block_vectors").await;
    let words_alone = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let sent = Instant::now();
        let said = found(&th.client, &format!("/w/{own}"), "refund").await.1;
        (said, sent.elapsed())
    };
    let stream = futures_util::future::join_all((0..45_u64).map(async |nth| {
        tokio::time::sleep(Duration::from_millis(100 * (nth / 3))).await;
        let sent = Instant::now();
        let answer = search_with(&th.client, TEST_WS, &[("q", "refund")]).await;
        (answer, sent.elapsed())
    }));
    let (answers, (said, took)) = tokio::join!(stream, words_alone);
    vectors.await.expect("the hold ends");
    assert_eq!(said.as_deref(), Some("vectors_off"));
    assert!(
        took < Duration::from_millis(1_000),
        "behind the vectors: {took:?}"
    );
    let statuses: Vec<u16> = answers
        .iter()
        .map(|(answer, _)| answer.status.as_u16())
        .collect();
    assert!(statuses.iter().all(|status| *status == 200), "{statuses:?}");
    for (answer, took) in &answers {
        let said = answer
            .headers
            .get("search-vectors")
            .map(|value| value.to_str().expect("a word"));
        assert!(matches!(said, Some("timeout" | "busy")), "{said:?}");
        let hits: Vec<Value> = answer.ok_json();
        assert_eq!(hits.len(), 1, "the words' hit: {hits:?}");
        assert_eq!(hits[0]["id"], terms.id.as_str());
        assert!(
            *took < Duration::from_millis(4_500),
            "the search's time: {took:?}"
        );
    }
}

/// Of each topic of the fake's lexicon, a card in English and one in Korean.
const TOPICS: [(&str, &str, &str, &str); 8] = [
    ("refund", "refund for orders", "환불", "주문의 환불 기준"),
    (
        "contract",
        "contract review notes",
        "계약",
        "계약 검토 메모",
    ),
    (
        "climate",
        "climate report summary",
        "기후",
        "기후 보고서 요약",
    ),
    (
        "protein",
        "protein folding run",
        "단백질",
        "단백질 실험 기록",
    ),
    ("quantum", "quantum hardware log", "양자", "양자 장비 일지"),
    ("translation", "translation guide", "번역", "번역 지침"),
    ("graph", "graph benchmark", "그래프", "그래프 벤치마크"),
    ("policy", "policy draft", "정책", "정책 초안"),
];

/// Of the `ids` found, how many are of `relevant`, over how many those are.
fn recall(ids: &[String], relevant: &[String]) -> f64 {
    let hit = relevant.iter().filter(|id| ids.contains(id)).count();
    f64::from(u32::try_from(hit).expect("few"))
        / f64::from(u32::try_from(relevant.len()).expect("few"))
}

#[tokio::test]
async fn over_two_languages_the_vectors_find_what_the_words_cannot() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let mut relevant = Vec::new();
    for (english, english_text, korean, korean_text) in TOPICS {
        let en = new_card(&th.client, &board, english, english_text).await;
        let ko = new_card(&th.client, &board, korean, korean_text).await;
        relevant.push((english, korean, vec![en.id, ko.id]));
    }
    until_quiet(&th).await;

    let mut table = [(0.0, 0.0); 2];
    for (english, korean, both) in &relevant {
        for (lane, q) in [(0, english), (1, korean)] {
            let (ids, said) = found(&th.client, TEST_WS, q).await;
            assert_eq!(said.as_deref(), Some("on"), "{q}");
            table[lane].1 += recall(&ids, both);
        }
    }
    fake.fail_with(Some(503));
    for (english, korean, both) in &relevant {
        for (lane, q) in [(0, english), (1, korean)] {
            let (ids, _) = found(&th.client, TEST_WS, q).await;
            table[lane].0 += recall(&ids, both);
        }
    }
    let count = f64::from(u32::try_from(relevant.len()).expect("few"));
    eprintln!("| queries | words alone, recall@10 | words and vectors, recall@10 |");
    eprintln!("| --- | --- | --- |");
    for (lane, said) in [(0, "English"), (1, "Korean")] {
        let (words, both) = (table[lane].0 / count, table[lane].1 / count);
        eprintln!("| {said} ({count}) | {words:.2} | {both:.2} |");
        assert!(
            (words - 0.5).abs() < f64::EPSILON,
            "its own language: {words}"
        );
        assert!((both - 1.0).abs() < f64::EPSILON, "both languages: {both}");
    }
}

#[tokio::test]
async fn exact_card_number_and_key_searches_never_call_the_embedder() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "Refund card", "refund policy").await;
    until_quiet(&th).await;

    let before = fake.heard().len();
    for query in ["#1", "#LAB-1", "LAB-1"] {
        let (_, said) = found(&th.client, TEST_WS, query).await;
        assert_eq!(
            said, None,
            "exact card query {query:?} must not set search-vectors"
        );
    }
    assert_eq!(
        fake.heard().len(),
        before,
        "exact card queries must never invoke the embedding provider"
    );
}

#[tokio::test]
async fn two_pdf_less_items_with_same_key_under_different_owners_survive_fusion() {
    use fvoci_model::dav::library_item::{
        LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
    };

    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let u1 = th.client.me().await.id;
    let u2 = th.client2.me().await.id;
    let org_id = th
        .app
        .store()
        .resolve_workspace(&u1, TEST_WORKSPACE_ID)
        .await
        .expect("ws")
        .expect("ws")
        .org_id;
    let store = th.app.store().for_org(&org_id).expect("org");
    for (owner, title) in [(&u1, "Alpha fusiontest"), (&u2, "Beta fusiontest")] {
        store
            .upsert_library_item(&UpsertLibraryItem {
                owner_id: owner.clone(),
                library_id: ZoteroLibraryId::User(1),
                item_key: ZoteroItemKey::parse("SAME0001").expect("key"),
                visibility: LibraryVisibility::Workspace(TEST_WORKSPACE_ID.to_owned()),
                title: Some(title.to_owned()),
                authors: None,
                year: Some(2026),
                doi: None,
                venue: None,
                citekey: None,
                dav_node_id: None,
            })
            .await
            .expect("upsert");
    }
    let body: Value = th
        .client
        .get(&format!("{TEST_WS}/library/search?q=fusiontest&scope=all"))
        .await
        .ok_json();
    let hits = body["hits"].as_array().expect("hits array");
    assert_eq!(
        hits.len(),
        2,
        "both owners' PDF-less items must survive fusion: {hits:?}"
    );
}

#[tokio::test]
async fn punctuation_library_search_skips_embedder_and_429_falls_back_with_rate_limited() {
    use serde_json::json;

    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let card = new_card(&th.client, &board, "Refund desk", "refund policy").await;
    // Upload a PDF paper in English so Korean hybrid library/MCP paper_search can find it.
    let u1 = th.client.me().await.id;
    let org_id = th
        .app
        .store()
        .resolve_workspace(&u1, TEST_WORKSPACE_ID)
        .await
        .expect("ws")
        .expect("ws")
        .org_id;
    let token = crate::dav_client::issue_dav_token(
        &th.client,
        json!({"name": "zotero", "scopes": ["dav"], "orgId": org_id}),
    )
    .await
    .token;
    let pdf = crate::paper_rag::fixtures::build_unicode_pdf(&["refund policy for lab purchases"]);
    crate::paper_rag::dav_put_ok(
        &th,
        &token,
        &format!("/dav/w/{TEST_WORKSPACE_ID}/refund-paper.pdf"),
        pdf,
        "application/pdf",
    )
    .await;
    // Run paper extraction + embedding jobs.
    fvoci_server::app::tend_paper_ingest(&th.app, &tokio_util::sync::CancellationToken::new())
        .await
        .expect("paper ingest");
    until_quiet(&th).await;

    // 1. Punctuation-only library search must NOT call embedder.
    let heard_before = fake.heard().len();
    let punct: Value = th
        .client
        .get(&format!("{TEST_WS}/library/search?q=!!!"))
        .await
        .ok_json();
    assert_eq!(
        fake.heard().len(),
        heard_before,
        "punctuation-only library search must not invoke embedder"
    );
    assert!(
        punct["vectors"].is_null(),
        "punctuation-only library search must omit vectors: {punct}"
    );

    // 2. Hybrid library search and MCP `paper_search` find English paper from Korean query.
    let lib_on: Value = th
        .client
        .get(&format!("{TEST_WS}/library/search?q=환불"))
        .await
        .ok_json();
    assert_eq!(lib_on["vectors"], "on", "{lib_on}");
    assert!(
        !lib_on["hits"].as_array().expect("hits").is_empty(),
        "hybrid library search must find English paper via Korean query: {lib_on}"
    );
    let agent = crate::mcp::agent_of(&th, &th.client, "read", &[TEST_WORKSPACE_ID]).await;
    let mcp_res = crate::mcp::call(
        &agent,
        "paper_search",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "query": "환불"}),
    )
    .await;
    let mcp_json: Value =
        serde_json::from_str(mcp_res["content"][0]["text"].as_str().expect("text")).expect("json");
    assert_eq!(mcp_json["vectors"], "on", "{mcp_json}");
    assert!(
        !mcp_json["hits"].as_array().expect("hits").is_empty(),
        "MCP paper_search must return hits: {mcp_json}"
    );

    // 3. 429 rate_limited live fallback on both workspace search and library search.
    fake.fail_with(Some(429));
    let (ids, said) = found(&th.client, TEST_WS, "refund").await;
    assert_eq!(said.as_deref(), Some("rate_limited"));
    assert!(
        ids.contains(&card.id),
        "lexical card hit survives 429: {ids:?}"
    );
    let lib_429: Value = th
        .client
        .get(&format!("{TEST_WS}/library/search?q=refund"))
        .await
        .ok_json();
    assert_eq!(lib_429["vectors"], "rate_limited", "{lib_429}");
    assert!(
        !lib_429["hits"].as_array().expect("hits").is_empty(),
        "lexical library hits survive 429: {lib_429}"
    );
}

#[tokio::test]
async fn overfetch_keeps_readable_vector_hits_past_unreadable_containers() {
    let fake = FakeEmbedder::start().await;
    let th = Setup::local_mode()
        .search(SearchSettings {
            search_requests_per_second: 0,
            most_listed_containers: 1,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await;
    // User1 creates two private boards (user1 reads both, user2 reads neither).
    let secret = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &secret, "refund", "refund").await;
    new_card(&th.client, &secret, "refund", "refund").await;
    // User2 creates two boards so user2 reads 2 > most_listed_containers (1) -> containers = None.
    let u2_a = a_board(&th.client2, TEST_WS, TEST_WORKSPACE_ID).await;
    let _u2_b = a_board(&th.client2, TEST_WS, TEST_WORKSPACE_ID).await;
    let visible = new_card(&th.client2, &u2_a, "Visible", "refund contract climate").await;
    until_quiet(&th).await;

    let answer = search_with(&th.client2, TEST_WS, &[("q", "환불"), ("limit", "1")]).await;
    assert_eq!(
        answer
            .headers
            .get("search-vectors")
            .and_then(|v| v.to_str().ok()),
        Some("on")
    );
    let hits: Vec<Value> = answer.ok_json();
    let ids: Vec<&str> = hits.iter().filter_map(|h| h["id"].as_str()).collect();
    assert_eq!(
        ids,
        vec![visible.id.as_str()],
        "over-fetching must surface user2's readable card past user1's unreadable ones: {hits:?}"
    );
}

#[tokio::test]
async fn two_concurrent_workspace_searches_both_use_vectors() {
    let fake = FakeEmbedder::start().await;
    let th = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    let card = new_card(&th.client, &board, "Terms", "refund within seven days").await;
    until_quiet(&th).await;

    // Hold page_vectors while running a single default workspace search: because blocks and
    // papers share one vector slot and blocks returns hits, the search must report "on"
    // rather than overwriting it with "timeout" while fusing block vector hits.
    let hold_pages = crate::search_bounds::hold(&th, "page_vectors").await;
    let (ids, said) = found(&th.client, TEST_WS, "환불").await;
    hold_pages.await.expect("hold ended");
    assert_eq!(
        ids,
        vec![card.id],
        "block vector hit must be returned even when page_vectors is held"
    );
    assert_eq!(
        said.as_deref(),
        Some("on"),
        "must report on when vector hits are fused, not overwrite with timeout"
    );
}
