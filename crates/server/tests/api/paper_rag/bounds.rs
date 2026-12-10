//! A search of the papers is a search of the database: one of the reader's allowance
//! (429), within the search's time (503 `search_unavailable`), and in one of the turns
//! of the searches of the database that run at once, so that it never holds more of the
//! pool than they may, through the library's route, the assistant's tool and the
//! workspace's one search alike.

use std::time::{Duration, Instant};

use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::search_with;
use crate::mcp::{agent_of, call, request, send};

/// How many searches of the database run at once (`search::DATABASE_SEARCHES_AT_ONCE`).
const AT_ONCE: i64 = 4;

async fn search(client: &Client, q: &str) -> ApiResponse {
    client.get(&format!("{TEST_WS}/library/search?q={q}")).await
}

/// What the assistant's `paper_search` answers `agent` for `query`: the problem of a
/// refusal, or what it found.
async fn tool_search(agent: &Client, query: &str) -> Value {
    let result = call(
        agent,
        "paper_search",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "query": query}),
    )
    .await;
    let text = result["content"][0]["text"].as_str().expect("a text");
    serde_json::from_str(text).expect("the text is JSON")
}

#[tokio::test]
async fn a_reader_searches_the_papers_only_so_often_by_the_route_and_the_tool() {
    let ts = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 1,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;

    let answers =
        futures_util::future::join_all((0..8).map(|_| search(&ts.client, "자연어"))).await;
    // The same user's allowance, spent above: the tool is told to wait too, as the
    // assistant's endpoint answers a refusal of its kind.
    let arguments = json!({"workspaceId": TEST_WORKSPACE_ID, "query": "자연어"});
    let tool = send(
        &agent,
        &request(
            "tools/call",
            &json!({"name": "paper_search", "arguments": arguments}),
        ),
    )
    .await;
    let other = search(&ts.client2, "자연어").await;
    ts.teardown().await;

    let limited: Vec<&ApiResponse> = answers
        .iter()
        .filter(|answer| answer.status == StatusCode::TOO_MANY_REQUESTS)
        .collect();
    let answered = answers
        .iter()
        .filter(|answer| answer.status == StatusCode::OK);
    assert_eq!(
        limited.len() + answered.count(),
        8,
        "answered, or told to wait"
    );
    assert!(
        !limited.is_empty(),
        "some of eight at once are told to wait"
    );
    for answer in limited {
        assert!(
            answer.headers.contains_key("retry-after"),
            "{:?}",
            answer.headers
        );
    }
    tool.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert!(
        tool.headers.contains_key("retry-after"),
        "{:?}",
        tool.headers
    );
    other.check_ok();
}

#[tokio::test]
async fn a_search_of_the_papers_past_its_time_is_a_503_by_the_route_and_the_tool() {
    let ts = Setup::native()
        .search(SearchSettings {
            timeout: Duration::ZERO,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;

    let late = search(&ts.client, "자연어").await;
    let tool = tool_search(&agent, "자연어").await;
    let me = ts.client.get("/users/me").await;
    ts.teardown().await;

    late.check_status(StatusCode::SERVICE_UNAVAILABLE);
    let problem = late.check_problem();
    assert_eq!(problem["reason"], "search_unavailable", "{problem}");
    assert_eq!(tool["status"], 503, "{tool}");
    assert_eq!(tool["reason"], "search_unavailable", "{tool}");
    me.check_ok();
}

/// A store of `ts`'s database on connections of its own: what it asks waits for none of
/// the server's.
async fn beside(ts: &TestServer) -> fvoci_store::Store {
    fvoci_store::Store::open(&ts.config.database_connection)
        .await
        .expect("the database answers")
}

/// Holds `library_pages`, which every search of the papers reads, for `seconds`.
async fn hold_the_pages(ts: &TestServer, seconds: u32) -> tokio::task::JoinHandle<()> {
    let store = beside(ts).await;
    let held = tokio::spawn(async move {
        store
            .execute_unchecked(&format!(
                "DO $held$ BEGIN LOCK TABLE library_pages IN ACCESS EXCLUSIVE MODE; \
                 PERFORM pg_sleep({seconds}); END $held$"
            ))
            .await
            .expect("the pages are held, then let go");
        store.close().await;
    });
    let store = beside(ts).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while on_the_pages(&store, Pages::Held).await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the pages are held");
    store.close().await;
    held
}

/// What a transaction has of `library_pages`.
#[derive(Debug, Clone, Copy)]
enum Pages {
    /// It holds them.
    Held,
    /// It waits for them.
    Awaited,
}

/// How many of this test database's transactions have `library_pages` as `pages` says.
async fn on_the_pages(store: &fvoci_store::Store, pages: Pages) -> i64 {
    let granted = matches!(pages, Pages::Held);
    store
        .count_rows(&format!(
            // In this test's database: the other tests' databases, copies of one
            // template, have a table of the same identifier.
            "pg_locks WHERE database = (SELECT oid FROM pg_database \
             WHERE datname = current_database()) \
             AND relation = 'library_pages'::regclass AND granted = {granted}"
        ))
        .await
        .expect("the locks are read")
}

#[tokio::test]
async fn searches_of_the_papers_hold_no_more_of_the_pool_than_their_turns() {
    let ts = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..SearchSettings::default()
        })
        .configure(|config| config.database_max_connections = 10)
        .start()
        .await
        .init_basic()
        .await;
    let held = hold_the_pages(&ts, 5).await;
    let store = beside(&ts).await;

    let sent = Instant::now();
    // Half by the library's route, half by the workspace's one search of the papers.
    let searches = futures_util::future::join_all((0..16).map(async |n| {
        if n % 2 == 0 {
            search(&ts.client, "자연어").await
        } else {
            search_with(&ts.client, TEST_WS, &[("q", "자연어"), ("scope", "papers")]).await
        }
    }));
    let watched = async {
        let mut most = 0;
        // Within the search's three seconds, every search has asked by then.
        while sent.elapsed() < Duration::from_millis(2_500) {
            most = most.max(on_the_pages(&store, Pages::Awaited).await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let me = tokio::time::timeout(Duration::from_secs(2), ts.client.get("/users/me")).await;
        (most, me)
    };
    let (answers, (most, me)) = tokio::join!(searches, watched);
    let took = sent.elapsed();
    held.await.expect("the hold ends");
    store.close().await;
    ts.teardown().await;

    let said: Vec<String> = answers
        .iter()
        .map(|answer| format!("{} {}", answer.status, answer.text()))
        .collect();
    assert!(
        (1..=AT_ONCE).contains(&most),
        "{most} searches of the papers waited in the database at once: {said:?}"
    );
    me.expect("the server answers while the papers are searched")
        .check_ok();
    for answer in &answers {
        answer.check_status(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(answer.check_problem()["reason"], "search_unavailable");
    }
    assert!(took < Duration::from_secs(5), "answered in {took:?}");
}
