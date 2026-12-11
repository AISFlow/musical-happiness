//! What a workspace search asks besides the bodies and the papers is a search of the
//! database as theirs are: the content of the trips, and the cards asked for by their
//! key (`LAB-1`), each in one of the turns of the searches of the database that run at
//! once and within the search's time. A table held keeps no more of the pool waiting
//! than the turns, and the search is a 503 `search_unavailable` by its time.

use std::time::{Duration, Instant};

use fvoci_model::Container;
use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WS, TestServer};
use crate::content_search::search_with;
use crate::trips::create_trip;

/// How many searches of the database run at once (`search::DATABASE_SEARCHES_AT_ONCE`).
const AT_ONCE: i64 = 4;

/// A server whose searches are never refused for being too many, on a pool of ten.
async fn started() -> TestServer {
    Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..SearchSettings::default()
        })
        .configure(|config| config.database_max_connections = 10)
        .start()
        .await
        .init_basic()
        .await
}

/// A store of `ts`'s database on connections of its own: what it asks waits for none of
/// the server's.
async fn beside(ts: &TestServer) -> fvoci_store::Store {
    fvoci_store::Store::open(&ts.config.database_connection)
        .await
        .expect("the database answers")
}

/// What a transaction has of a table.
#[derive(Debug, Clone, Copy)]
enum Lock {
    /// It holds it.
    Held,
    /// It waits for it.
    Awaited,
}

/// How many of this test database's transactions have `table` as `lock` says.
async fn on(store: &fvoci_store::Store, table: &str, lock: Lock) -> i64 {
    let granted = matches!(lock, Lock::Held);
    store
        .count_rows(&format!(
            "pg_locks WHERE database = (SELECT oid FROM pg_database \
             WHERE datname = current_database()) \
             AND relation = '{table}'::regclass AND granted = {granted}"
        ))
        .await
        .expect("the locks are read")
}

/// Holds `table` for five seconds, from once it is held.
pub(crate) async fn hold(ts: &TestServer, table: &'static str) -> tokio::task::JoinHandle<()> {
    let store = beside(ts).await;
    let held = tokio::spawn(async move {
        store
            .execute_unchecked(&format!(
                "DO $held$ BEGIN LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE; \
                 PERFORM pg_sleep(5); END $held$"
            ))
            .await
            .expect("the table is held, then let go");
        store.close().await;
    });
    let store = beside(ts).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while on(&store, table, Lock::Held).await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the table is held");
    store.close().await;
    held
}

/// Sixteen searches for `q` at once while `table` is held: no more than the turns wait
/// for it, each is a 503 by the search's time, and the server answers meanwhile.
async fn searched_while_held(ts: TestServer, table: &'static str, q: &str) {
    let held = hold(&ts, table).await;
    let store = beside(&ts).await;
    let sent = Instant::now();
    let searches = futures_util::future::join_all(
        (0..16).map(async |_| search_with(&ts.client, TEST_WS, &[("q", q)]).await),
    );
    let watched = async {
        let mut most = 0;
        // Within the search's three seconds, every search has asked by then.
        while sent.elapsed() < Duration::from_millis(2_500) {
            most = most.max(on(&store, table, Lock::Awaited).await);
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
        "{most} searches waited for {table} at once: {said:?}"
    );
    me.expect("the server answers while it is held").check_ok();
    for answer in &answers {
        answer.check_status(StatusCode::SERVICE_UNAVAILABLE);
        let problem = answer.check_problem();
        assert_eq!(problem["reason"], "search_unavailable", "{problem}");
    }
    assert!(took < Duration::from_secs(5), "answered in {took:?}");
}

#[tokio::test]
async fn a_search_of_the_trips_waits_in_a_turn_and_no_longer_than_the_search() {
    let ts = started().await;
    create_trip(&ts.client, TEST_WS, "제주 여행", "private").await;
    // Found in no title and no note: the trips' expenses are read.
    searched_while_held(ts, "trip_expenses", "없는낱말").await;
}

#[tokio::test]
async fn a_card_asked_for_by_its_key_is_looked_for_in_a_turn_and_no_longer_than_the_search() {
    let ts = started().await;
    let _: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Lab", "visibility": "private", "cardIdPrefix": "LAB"}),
        )
        .await
        .created_json();
    searched_while_held(ts, "blocks", "LAB-1").await;
}
