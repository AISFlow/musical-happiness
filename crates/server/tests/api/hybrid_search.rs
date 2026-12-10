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
