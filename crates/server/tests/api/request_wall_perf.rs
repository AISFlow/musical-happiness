//! Quantitative verification and adversarial 0ms revocation tests for the revision-exact
//! zero-RTT request wall (`AuthRevision`, `AuthCache`, and `RequestWall`).
//!
//! Covers:
//! - Assertion A: DB round-trip collapse (`4` cold store calls -> `1` warm store call,
//!   `-75%` DB calls) on container reads, file info reads, personal API tokens, shared
//!   read tokens, metadata freshness after `PATCH`, card-write cache preservation, and
//!   same-workspace anti-enumeration parity.
//! - Assertion B: 64-concurrent-task burst (`640` requests against an `8`-connection pool)
//!   comparing revision-cached vs uncached RPS, p50, p95, p99 latency, and store calls.
//! - Assertion C: Adversarial 0ms revocation probes across concurrent traffic for all 9
//!   revocation triggers (i)–(ix).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::{Container, ContainerVisibility, IssuedApiToken};
use fvoci_store::testing::time_sql;
use fvoci_store::{Access, Call, DbType, Observer, SuspensionAction, SuspensionOutcome};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::json;
use tokio::sync::Barrier;

use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
    UNKNOWN_ID, USER1_USERNAME,
};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, server_for, set_provider};
use crate::sso::{Passwords, admin_through_provider, require_sso};

/// Counts `Store` reads and writes observed via [`fvoci_store::Store::observe`].
#[derive(Debug, Clone, Default)]
struct CallCounter {
    reads: Arc<AtomicU64>,
    writes: Arc<AtomicU64>,
}

impl CallCounter {
    fn reset(&self) {
        self.reads.store(0, Ordering::SeqCst);
        self.writes.store(0, Ordering::SeqCst);
    }

    fn reads(&self) -> u64 {
        self.reads.load(Ordering::SeqCst)
    }

    fn total(&self) -> u64 {
        self.reads.load(Ordering::SeqCst) + self.writes.load(Ordering::SeqCst)
    }
}

impl Observer for CallCounter {
    fn called(&self, call: Call) {
        match call.access {
            Access::Read => {
                self.reads.fetch_add(1, Ordering::SeqCst);
            }
            Access::Write => {
                self.writes.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    fn waited_for_connection(&self, _db: DbType, _waited: Duration) {}
}

fn install_counter(ts: &TestServer) -> CallCounter {
    let counter = CallCounter::default();
    assert!(
        ts.app.store().observe(Box::new(counter.clone())),
        "store observer installed once"
    );
    counter
}

fn percentile_us(sorted: &[u128], pct: usize) -> u128 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (sorted.len().saturating_sub(1) * pct) / 100;
    sorted[idx]
}

async fn run_concurrent_burst(
    client: &Client,
    path: &str,
    concurrency: usize,
    per_task: usize,
) -> (Duration, Vec<u128>) {
    let barrier = Arc::new(Barrier::new(concurrency));
    let mut handles = Vec::with_capacity(concurrency);
    let started = Instant::now();
    for _ in 0..concurrency {
        let client = client.clone();
        let path = path.to_owned();
        let barrier = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            let mut lats = Vec::with_capacity(per_task);
            barrier.wait().await;
            for _ in 0..per_task {
                let req_start = Instant::now();
                let resp = client.get(&path).await;
                let elapsed = req_start.elapsed().as_micros();
                resp.check_ok();
                lats.push(elapsed);
            }
            lats
        }));
    }
    let mut all_lats = Vec::with_capacity(concurrency * per_task);
    for handle in handles {
        all_lats.extend(handle.await.expect("worker task joined"));
    }
    let wall = started.elapsed();
    all_lats.sort_unstable();
    (wall, all_lats)
}

async fn upload_test_file(ts: &TestServer, container_id: &str) -> String {
    let part = Part::bytes(b"hello-world".to_vec()).file_name("note.txt");
    let request = ts
        .client
        .request(
            Method::POST,
            &format!("{TEST_WS}/containers/{container_id}/files"),
        )
        .multipart(Form::new().part("file", part));
    let uploaded = Client::send(request).await;
    uploaded.check_created();
    uploaded.value()["fileId"]
        .as_str()
        .expect("uploaded file id")
        .to_owned()
}

/// Assertion A (part 1): Steady-state container views and file info reads collapse from
/// 4 DB calls on cold first call to 1 DB call on warm calls (`-75%`), while preserving
/// card-write warmth and 0ms metadata freshness after `PATCH`.
#[tokio::test]
async fn assertion_a_db_round_trip_collapse_views_files_and_card_warmth() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let file_id = upload_test_file(&ts, &board.id).await;
    assert!(
        ts.app.finish_background(Duration::from_secs(5)).await,
        "fixture background work drains before observing"
    );

    // Force fresh auth + visibility revisions so the first observed GET is genuinely cold.
    let user1_id = ts.client.me().await.id;
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE sessions SET last_used_at = last_used_at WHERE user_id = '{user1_id}'"
        ))
        .await
        .expect("flush auth revision");
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE containers SET visibility = visibility WHERE id = '{}'",
            board.id
        ))
        .await
        .expect("flush visibility revision");

    let counter = install_counter(&ts);
    let views_path = format!("{TEST_WS}/boards/{}/views", board.id);
    let file_info_path = format!("{TEST_WS}/containers/{}/files/{file_id}/info", board.id);

    // 1. Cold GET /boards/{id}/views => 4 DB reads (session + workspace + container + views).
    counter.reset();
    ts.client.get(&views_path).await.check_ok();
    assert_eq!(
        counter.total(),
        4,
        "cold board views read must perform 4 store calls (session, workspace, container, views)"
    );

    // 2. Warm GET /boards/{id}/views => 1 DB read (-75% DB calls!).
    counter.reset();
    ts.client.get(&views_path).await.check_ok();
    assert_eq!(
        counter.total(),
        1,
        "warm board views read must collapse to 1 store call (-75%)"
    );

    // 3. Warm GET /containers/{id}/files/{fileId}/info => 1 DB read!
    counter.reset();
    ts.client.get(&file_info_path).await.check_ok();
    assert_eq!(
        counter.total(),
        1,
        "warm file info read must collapse to 1 store call (-75%)"
    );

    // 4. Creating a card must NOT invalidate the request wall (next warm views read == 1!).
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Card 1"}),
        )
        .await
        .check_created();
    assert!(
        ts.app.finish_background(Duration::from_secs(5)).await,
        "card broadcast finishes"
    );
    counter.reset();
    ts.client.get(&views_path).await.check_ok();
    assert_eq!(
        counter.total(),
        1,
        "card creation must keep container access wall warm (1 store call)"
    );

    // 5. Patching board title updates ContainerRevision: GET /containers/{id} is 0ms fresh!
    let container_path = format!("{TEST_WS}/containers/{}", board.id);
    let before: Container = ts.client.get(&container_path).await.ok_json();
    assert_eq!(before.title, board.title, "initial board title");
    ts.client
        .patch(&container_path, &json!({"title": "Renamed Board"}))
        .await
        .check_ok();
    let after: Container = ts.client.get(&container_path).await.ok_json();
    assert_eq!(
        after.title, "Renamed Board",
        "title-only patch must be immediately visible through cached container_access"
    );

    ts.teardown().await;
}

/// Assertion A (part 2): Personal API tokens collapse to 1 DB call, shared read tokens
/// cache positive lookups, and unauthorized probes preserve same-workspace anti-enumeration.
#[tokio::test]
async fn assertion_a_api_token_shared_link_and_anti_enumeration() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let read_token = ts.share(&board.id).await;
    let issued: IssuedApiToken = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "wall-bench-token",
                "scope": "read",
                "workspaceIds": [TEST_WORKSPACE_ID],
            }),
        )
        .await
        .created_json();
    let api_client = ts.client_with_token(&issued.token);
    assert!(
        ts.app.finish_background(Duration::from_secs(5)).await,
        "fixture background work drains before observing"
    );

    let counter = install_counter(&ts);
    let views_path = format!("{TEST_WS}/boards/{}/views", board.id);

    // 1. Personal API token steady-state read collapses to 1 DB read (after initial
    //    last_used_at recording on request 1 + cache populate on request 2).
    api_client.get(&views_path).await.check_ok();
    api_client.get(&views_path).await.check_ok();
    counter.reset();
    api_client.get(&views_path).await.check_ok();
    assert_eq!(
        counter.total(),
        1,
        "warm API-token board views read must collapse to 1 store call"
    );

    // 2. Shared read token caches positive shared_container lookup: warm read skips it.
    let shared_path = format!(
        "/shared/{}/blocks?type=view&readToken={read_token}",
        board.id
    );
    counter.reset();
    ts.anonymous().get(&shared_path).await.check_ok();
    let shared_cold = counter.reads();
    counter.reset();
    ts.anonymous().get(&shared_path).await.check_ok();
    let shared_warm = counter.reads();
    assert_eq!(
        shared_warm + 1,
        shared_cold,
        "warm shared read token skips shared_container DB call (cold={shared_cold}, warm={shared_warm})"
    );

    // 3. Anti-enumeration: unauthorized user2 probing hidden private board in SAME workspace
    //    vs nonexistent UUID executes identical DB reads (neither cached!).
    let hidden_same_ws = format!("{TEST_WS}/boards/{}/views", board.id);
    let absent_same_ws = format!("{TEST_WS}/boards/{UNKNOWN_ID}/views");
    ts.client2.get(&hidden_same_ws).await.check_not_found();
    ts.client2.get(&absent_same_ws).await.check_not_found();
    counter.reset();
    ts.client2.get(&hidden_same_ws).await.check_not_found();
    let hidden_reads = counter.reads();
    counter.reset();
    ts.client2.get(&absent_same_ws).await.check_not_found();
    let absent_reads = counter.reads();
    assert_eq!(
        hidden_reads, absent_reads,
        "same-workspace hidden private board ({hidden_reads}) and absent UUID ({absent_reads}) must perform identical DB reads"
    );
    assert_eq!(
        hidden_reads, 1,
        "negative container lookup performs exactly 1 DB read (session + workspace hit cache)"
    );

    ts.teardown().await;
}

/// Assertion B: 64-concurrent-task burst (`640` requests against an `8`-connection pool)
/// comparing revision-cached (1 DB call/req) vs uncached fallback (4 DB calls/req).
#[tokio::test]
async fn assertion_b_concurrency_throughput_and_p99_against_8_conn_pool() {
    const CONCURRENCY: usize = 64;
    const PER_TASK: usize = 10;
    const TOTAL_REQUESTS: u64 = 640;

    let ts = Setup::native()
        .configure(|config| config.database_max_connections = 8)
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let views_path = format!("{TEST_WS}/boards/{}/views", board.id);
    assert!(
        ts.app.finish_background(Duration::from_secs(5)).await,
        "background work finishes"
    );

    // Warm the DB buffer pool and request wall before measuring.
    for _ in 0..8 {
        ts.client.get(&views_path).await.check_ok();
    }

    let counter = install_counter(&ts);

    // 1. Revision-cached burst (1 DB call/req).
    counter.reset();
    let (cached_wall, cached_lats) =
        run_concurrent_burst(&ts.client, &views_path, CONCURRENCY, PER_TASK).await;
    let cached_calls = counter.total();
    assert_eq!(
        cached_calls, TOTAL_REQUESTS,
        "cached 64x10 burst must execute exactly {TOTAL_REQUESTS} store calls (1/req), got {cached_calls}"
    );

    // 2. Trigger real !cacheable() fallback on both auth and visibility so every request
    //    bypasses all 3 preamble caches and hits all 4 DB queries (identical to uncached).
    ts.app.store().abandon_auth_write_for_test().await;
    ts.app
        .store()
        .scoped(fvoci_store::Tenant::Unset)
        .abandon_visibility_write_for_test()
        .await;
    assert!(
        !ts.app.store().auth_revision().await.cacheable(),
        "auth revision enters unsettled uncached window"
    );
    assert!(
        !ts.app.store().visibility_version().await.cacheable(),
        "visibility revision enters unsettled uncached window"
    );

    counter.reset();
    let (uncached_wall, uncached_lats) =
        run_concurrent_burst(&ts.client, &views_path, CONCURRENCY, PER_TASK).await;
    let uncached_calls = counter.total();
    assert_eq!(
        uncached_calls,
        TOTAL_REQUESTS * 4,
        "uncached 64x10 burst must execute exactly {} store calls (4/req), got {uncached_calls}",
        TOTAL_REQUESTS * 4
    );

    let total_f64 = f64::from(u32::try_from(TOTAL_REQUESTS).expect("fits u32"));
    let cached_rps = total_f64 / cached_wall.as_secs_f64();
    let uncached_rps = total_f64 / uncached_wall.as_secs_f64();
    let speedup = cached_rps / uncached_rps;
    println!(
        "REQUEST_WALL_BENCH db={} pool=8 concurrency={} total={} \
         uncached_calls={} cached_calls={} \
         uncached_rps={:.1} cached_rps={:.1} speedup={:.2}x \
         uncached_p50_us={} uncached_p95_us={} uncached_p99_us={} \
         cached_p50_us={} cached_p95_us={} cached_p99_us={}",
        ts.app.store().db_type().as_str(),
        CONCURRENCY,
        TOTAL_REQUESTS,
        uncached_calls,
        cached_calls,
        uncached_rps,
        cached_rps,
        speedup,
        percentile_us(&uncached_lats, 50),
        percentile_us(&uncached_lats, 95),
        percentile_us(&uncached_lats, 99),
        percentile_us(&cached_lats, 50),
        percentile_us(&cached_lats, 95),
        percentile_us(&cached_lats, 99),
    );

    if ts.app.store().db_type() == DbType::Postgres {
        assert!(
            cached_rps > uncached_rps,
            "on PostgreSQL 18 with an 8-connection pool, cached RPS ({cached_rps:.1}) must exceed uncached RPS ({uncached_rps:.1})"
        );
    }

    ts.teardown().await;
}

/// Runs `CONCURRENT` readers in a tight loop while `revoke` executes; once `revoke`
/// returns, every request started after that instant must match `expected_status` with
/// zero stale 200 responses.
async fn assert_zero_stale_after_revocation<F, Fut>(
    client: &Client,
    path: &str,
    expected_status: StatusCode,
    expected_reason: Option<&str>,
    label: &str,
    revoke: F,
) where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    const WORKERS: usize = 8;
    const POST_ROUNDS: usize = 4;

    // Confirm warm authorized access before revocation.
    client.get(path).await.check_ok();
    client.get(path).await.check_ok();

    let revoked = Arc::new(AtomicBool::new(false));
    let stale_after = Arc::new(AtomicUsize::new(0));
    let expected_hits = Arc::new(AtomicUsize::new(0));
    let wrong_status = Arc::new(AtomicUsize::new(0));
    let allow_shared_rate_limit = path.starts_with("/shared/");
    let stop = Arc::new(AtomicBool::new(false));
    let mut readers = Vec::with_capacity(WORKERS);
    for _ in 0..WORKERS {
        let client = client.clone();
        let path = path.to_owned();
        let revoked = Arc::clone(&revoked);
        let stale_after = Arc::clone(&stale_after);
        let stop = Arc::clone(&stop);
        readers.push(tokio::spawn(async move {
            while !stop.load(Ordering::Acquire) {
                let started_after = revoked.load(Ordering::Acquire);
                let resp = client.get(&path).await;
                if started_after && resp.status == StatusCode::OK {
                    stale_after.fetch_add(1, Ordering::SeqCst);
                }
                tokio::task::yield_now().await;
            }
        }));
    }

    // Let concurrent warm traffic run briefly, then revoke.
    tokio::time::sleep(Duration::from_millis(15)).await;
    revoke().await;
    // Flip immediately at 0ms post-revocation!
    revoked.store(true, Ordering::Release);

    // Fire an immediate synchronized concurrent wave at 0ms after revocation completes.
    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut post_wave = Vec::with_capacity(WORKERS);
    for _ in 0..WORKERS {
        let client = client.clone();
        let path = path.to_owned();
        let expected_reason = expected_reason.map(str::to_owned);
        let barrier = Arc::clone(&barrier);
        let stale_after = Arc::clone(&stale_after);
        let expected_hits = Arc::clone(&expected_hits);
        let wrong_status = Arc::clone(&wrong_status);
        post_wave.push(tokio::spawn(async move {
            barrier.wait().await;
            for _ in 0..POST_ROUNDS {
                let resp = client.get(&path).await;
                if resp.status == StatusCode::OK {
                    stale_after.fetch_add(1, Ordering::SeqCst);
                } else if resp.status == expected_status
                    && expected_reason
                        .as_deref()
                        .is_none_or(|reason| resp.error_reason() == reason)
                {
                    expected_hits.fetch_add(1, Ordering::SeqCst);
                } else if allow_shared_rate_limit && resp.status == StatusCode::TOO_MANY_REQUESTS {
                    // Repeated 404 probes on /shared/{id} engage the per-IP read-token limiter.
                } else {
                    wrong_status.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for handle in post_wave {
        handle.await.expect("post-revocation wave task joined");
    }
    stop.store(true, Ordering::Release);
    for handle in readers {
        handle.await.expect("background reader joined");
    }

    assert_eq!(
        stale_after.load(Ordering::SeqCst),
        0,
        "{label}: observed stale 200 OK responses after revocation!"
    );
    assert!(
        expected_hits.load(Ordering::SeqCst) > 0,
        "{label}: expected at least one {expected_status} ({expected_reason:?}) response after revocation"
    );
    assert_eq!(
        wrong_status.load(Ordering::SeqCst),
        0,
        "{label}: unexpected status/reason after revocation (wanted {expected_status} / {expected_reason:?})"
    );
}

async fn login_client(ts: &TestServer, username: &str, password: &str) -> (String, Client) {
    let response = ts
        .anonymous()
        .post(
            "/login",
            &json!({"username": username, "password": password}),
        )
        .await;
    response.check_no_content();
    let token = response
        .session_cookie()
        .expect("login sets session cookie");
    let client = ts.client_with_token(&token);
    (token, client)
}

/// Assertion C (iv), (vii): Adversarial 0ms revocation probes for board privacy flip,
/// board member removal, board trashing, and public read-token revocation.
#[tokio::test]
async fn assertion_c_board_and_share_revocations() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;

    let open_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let open_views = format!("{TEST_WS}/boards/{}/views", open_board.id);

    let member_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{}/members", member_board.id),
            &json!({"userId": user2.id, "role": "viewer"}),
        )
        .await
        .check_ok();
    let member_views = format!("{TEST_WS}/boards/{}/views", member_board.id);

    let trash_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let trash_views = format!("{TEST_WS}/boards/{}/views", trash_board.id);

    // (iv-a) Board flips open -> private: immediate 404 for non-member user2.
    assert_zero_stale_after_revocation(
        &ts.client2,
        &open_views,
        StatusCode::NOT_FOUND,
        None,
        "iv-a open->private",
        || async {
            ts.client
                .patch(
                    &format!("{TEST_WS}/containers/{}", open_board.id),
                    &json!({"visibility": "private"}),
                )
                .await
                .check_ok();
        },
    )
    .await;

    // (iv-b) Member removed from private board: immediate 404 for user2.
    assert_zero_stale_after_revocation(
        &ts.client2,
        &member_views,
        StatusCode::NOT_FOUND,
        None,
        "iv-b board member removed",
        || async {
            ts.client
                .delete(&format!(
                    "{TEST_WS}/containers/{}/members/{}",
                    member_board.id, user2.id
                ))
                .await
                .check_no_content();
        },
    )
    .await;

    // (iv-c) Board trashed: immediate 404.
    assert_zero_stale_after_revocation(
        &ts.client2,
        &trash_views,
        StatusCode::NOT_FOUND,
        None,
        "iv-c board trashed",
        || async {
            ts.client
                .delete(&format!("{TEST_WS}/containers/{}", trash_board.id))
                .await
                .check_no_content();
        },
    )
    .await;

    // (vii) Public read token revoked: immediate 404.
    let shared_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let read_token = ts.share(&shared_board.id).await;
    let shared_path = format!(
        "/shared/{}/blocks?type=view&readToken={read_token}",
        shared_board.id
    );
    assert_zero_stale_after_revocation(
        &ts.anonymous(),
        &shared_path,
        StatusCode::NOT_FOUND,
        None,
        "vii public read token revoked",
        || async {
            ts.client
                .post(
                    &format!("{TEST_WS}/containers/{}/public-link", shared_board.id),
                    &json!({"enabled": false}),
                )
                .await
                .check_ok();
        },
    )
    .await;

    ts.teardown().await;
}

/// Assertion C (iii), (vi): Adversarial 0ms revocation probes for personal API token
/// revocation, workspace member demotion to guest, and workspace member removal.
#[tokio::test]
async fn assertion_c_api_token_and_workspace_revocations() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;

    // (vi) Personal API token revoked: immediate 401.
    let token_board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let token_views = format!("{ROOT_WS}/boards/{}/views", token_board.id);
    let issued: IssuedApiToken = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "revoke-me",
                "scope": "read",
                "workspaceIds": [ROOT_WORKSPACE_ID],
            }),
        )
        .await
        .created_json();
    let pat_client = ts.client_with_token(&issued.token);
    assert_zero_stale_after_revocation(
        &pat_client,
        &token_views,
        StatusCode::UNAUTHORIZED,
        None,
        "vi api token revoked",
        || async {
            ts.client
                .delete(&format!("/users/me/api-tokens/{}", issued.api_token.id))
                .await
                .check_no_content();
        },
    )
    .await;

    // (iii-a) Workspace member demoted to guest: immediate 404 on open board.
    assert_zero_stale_after_revocation(
        &ts.client2,
        &token_views,
        StatusCode::NOT_FOUND,
        None,
        "iii-a workspace member demoted to guest",
        || async {
            ts.client
                .put(
                    &format!("{ROOT_WS}/members/{}", user2.id),
                    &json!({"role": "guest"}),
                )
                .await
                .check_ok();
        },
    )
    .await;

    // (iii-b) User removed from workspace: immediate 404 on board they were a member of.
    let kept_board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    ts.client
        .post(
            &format!("{ROOT_WS}/containers/{}/members", kept_board.id),
            &json!({"userId": user2.id, "role": "viewer"}),
        )
        .await
        .check_ok();
    let kept_views = format!("{ROOT_WS}/boards/{}/views", kept_board.id);
    assert_zero_stale_after_revocation(
        &ts.client2,
        &kept_views,
        StatusCode::NOT_FOUND,
        None,
        "iii-b user removed from workspace",
        || async {
            ts.client
                .delete(&format!("{ROOT_WS}/members/{}", user2.id))
                .await
                .check_no_content();
        },
    )
    .await;

    ts.teardown().await;
}

/// Assertion C (i), (ii): Adversarial 0ms revocation probes for logout and
/// `users.processing_suspended_at`.
#[tokio::test]
async fn assertion_c_session_logout_and_suspension_revocations() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2 = ts.client2.me().await;
    let root_board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let root_views = format!("{ROOT_WS}/boards/{}/views", root_board.id);

    // (ii) users.processing_suspended_at set: immediate 403 processing_suspended on API token
    //      and immediate 401 on invalidated session.
    let user2_pat: IssuedApiToken = ts
        .client2
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "suspend-check",
                "scope": "read",
                "workspaceIds": [ROOT_WORKSPACE_ID],
            }),
        )
        .await
        .created_json();
    let user2_pat_client = ts.client_with_token(&user2_pat.token);
    user2_pat_client.get(&root_views).await.check_ok();
    assert_zero_stale_after_revocation(
        &user2_pat_client,
        &root_views,
        StatusCode::FORBIDDEN,
        Some("processing_suspended"),
        "ii processing_suspended_at on api token",
        || async {
            let outcome = ts
                .app
                .store()
                .operator_set_processing_suspended(
                    &user2.id,
                    SuspensionAction::Suspend { reason: "review" },
                    fvoci_server::auth::now_millis(),
                    None,
                )
                .await
                .expect("user2 suspended");
            assert!(
                matches!(outcome, SuspensionOutcome::Applied(_)),
                "user2 suspension must apply, got {outcome:?}"
            );
        },
    )
    .await;
    ts.client2.get(&root_views).await.check_unauthorized();

    // (i) Session logs out: immediate 401.
    let (_, logout_client) = login_client(&ts, USER1_USERNAME, PASSWORD).await;
    assert_zero_stale_after_revocation(
        &logout_client,
        &root_views,
        StatusCode::UNAUTHORIZED,
        None,
        "i session logout",
        || async {
            logout_client.post_empty("/logout").await.check_no_content();
        },
    )
    .await;

    ts.teardown().await;
}

/// Assertion C (viii), (ix): Adversarial 0ms revocation probes for raw `execute_unchecked`
/// updates to `sessions` and `users`, plus abandoned auth-write `!cacheable()` fallback.
#[tokio::test]
async fn assertion_c_raw_sql_and_abandoned_write_revocations() {
    let ts = Setup::native().start().await.init_basic().await;
    let user1_id = ts.client.me().await.id;
    let root_board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let root_views = format!("{ROOT_WS}/boards/{}/views", root_board.id);

    // (viii-a) Raw execute_unchecked deletes session directly: immediate 401.
    let (raw_token, raw_client) = login_client(&ts, USER1_USERNAME, PASSWORD).await;
    let raw_digest = fvoci_server::auth::secret::token_digest(&raw_token);
    assert_zero_stale_after_revocation(
        &raw_client,
        &root_views,
        StatusCode::UNAUTHORIZED,
        None,
        "viii-a raw execute_unchecked on sessions",
        || async {
            ts.app
                .store()
                .execute_unchecked(&format!(
                    "DELETE FROM sessions WHERE token_hash = '{raw_digest}'"
                ))
                .await
                .expect("raw session delete");
        },
    )
    .await;

    // (viii-b) Raw execute_unchecked sets users.processing_suspended_at: immediate 403.
    let now_sql = time_sql(fvoci_server::auth::now_millis());
    assert_zero_stale_after_revocation(
        &ts.client,
        &root_views,
        StatusCode::FORBIDDEN,
        Some("processing_suspended"),
        "viii-b raw execute_unchecked on users",
        || async {
            ts.app
                .store()
                .execute_unchecked(&format!(
                    "UPDATE users SET processing_suspended_at = {now_sql}, \
                     processing_suspended_reason = 'raw-sql-check' WHERE id = '{user1_id}'"
                ))
                .await
                .expect("raw user suspend");
        },
    )
    .await;
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = NULL, \
             processing_suspended_reason = NULL WHERE id = '{user1_id}'"
        ))
        .await
        .expect("raw user resume");

    // (ix) Abandoned auth write triggers !cacheable() safety fallback.
    ts.client.get(&root_views).await.check_ok();
    let counter = install_counter(&ts);
    counter.reset();
    ts.client.get(&root_views).await.check_ok();
    assert_eq!(counter.reads(), 1, "warm request hits cache before abandon");

    ts.app.store().abandon_auth_write_for_test().await;
    assert!(
        !ts.app.store().auth_revision().await.cacheable(),
        "auth revision must be uncacheable after abandoned write"
    );
    counter.reset();
    ts.client.get(&root_views).await.check_ok();
    assert!(
        counter.reads() >= 3,
        "abandoned auth write must force session + workspace cache bypass (>=3 reads, got {})",
        counter.reads()
    );

    ts.teardown().await;
}

/// Assertion C (v): Organization flips `sso_required = true` -> warm password session
/// receives immediate 401 `sso_required` with 0 stale authorized responses.
#[tokio::test]
async fn assertion_c_v_org_flips_sso_required_zero_ms_revocation() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let admin_sso = admin_through_provider(&ts, &fake, &org_id).await;
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let views_path = format!("{ROOT_WS}/boards/{}/views", board.id);

    // Warm password session (ts.client) on the board before requiring SSO.
    assert_zero_stale_after_revocation(
        &ts.client,
        &views_path,
        StatusCode::UNAUTHORIZED,
        Some("sso_required"),
        "v org flips sso_required",
        || async {
            require_sso(&admin_sso, &org_id, &fake, Passwords::Refused)
                .await
                .check_ok();
        },
    )
    .await;

    // Sanity check: the SSO-authenticated admin session still enters with 200 OK.
    admin_sso.get(&views_path).await.check_ok();

    ts.teardown().await;
    fake.stop();
}
