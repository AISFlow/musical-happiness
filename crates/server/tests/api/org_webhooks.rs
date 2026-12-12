//! The webhooks of an organization through its API: an administrator registers an
//! endpoint and is told its secret once; what is posted to it is signed with that
//! secret and names its event; an endpoint that keeps failing is tried again later,
//! then turned off, and its administrators are told; a delivery may be asked for again;
//! an address that is not public is refused, and so is a member that is `null`; a
//! receiver that does not answer holds up no shutdown; a slow endpoint holds up its own
//! deliveries alone; a run that loses the lock of the server did not do its work; an
//! organization asks again for so many deliveries at once; a test is asked for again
//! once no other is still to be posted.

use aws_lc_rs::hmac;
use fvoci_model::Notification;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::oidc::org_of;
use crate::webhook_sink::{Heard, WebhookSink, deliver, register, with_webhooks};

/// A server that registers webhooks and turns an endpoint off at its second failure
/// in a row, a delivery failing for good at its third.
fn failing_soon(config: &mut fvoci_server::config::Configuration) {
    with_webhooks(config);
    config.webhooks.webhook_disable_after_failures = 2;
    config.webhooks.webhook_max_attempts = 3;
}

async fn webhooks_server() -> (TestServer, String) {
    let th = Setup::local_mode()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    (th, org)
}

/// The signatures of `heard`, `v1` by `v1`.
fn signatures(heard: &Heard) -> Vec<String> {
    let header = heard
        .headers
        .get("fvoci-signature")
        .and_then(|value| value.to_str().ok())
        .expect("a signature");
    header.split(",v1=").skip(1).map(str::to_owned).collect()
}

/// Whether `heard` is signed with `secret`, as a receiver checks it: one of its `v1` is
/// the HMAC-SHA256 of `t`, a dot and the body, by the secret's text.
fn signed_with(heard: &Heard, secret: &str) -> bool {
    let header = heard
        .headers
        .get("fvoci-signature")
        .and_then(|value| value.to_str().ok())
        .expect("a signature");
    let Some(t) = header
        .strip_prefix("t=")
        .and_then(|rest| rest.split(',').next())
    else {
        panic!("t=<seconds>,v1=<hex>: {header}");
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut signed = format!("{t}.").into_bytes();
    signed.extend_from_slice(&heard.raw);
    signatures(heard).iter().any(|v1| {
        (0..v1.len())
            .step_by(2)
            .map(|at| {
                v1.get(at..at + 2)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            })
            .collect::<Option<Vec<u8>>>()
            .is_some_and(|tag| hmac::verify(&key, &signed, &tag).is_ok())
    })
}

async fn deliveries(th: &TestServer, org: &str, endpoint: &str, query: &str) -> Vec<Value> {
    th.client
        .get(&format!("/org/{org}/webhooks/{endpoint}/deliveries{query}"))
        .await
        .ok_json()
}

/// The endpoint as the organization lists it (`listWebhooks`).
async fn endpoint_of(th: &TestServer, org: &str, endpoint: &str) -> Value {
    let listed: Vec<Value> = th
        .client
        .get(&format!("/org/{org}/webhooks"))
        .await
        .ok_json();
    listed
        .into_iter()
        .find(|listed| listed["id"] == endpoint)
        .unwrap_or_else(|| panic!("the organization lists the endpoint {endpoint}"))
}

#[tokio::test]
async fn an_administrator_registers_an_endpoint_and_is_told_its_secret_once() {
    let (th, org) = webhooks_server().await;
    let sink = WebhookSink::start().await;
    let base = format!("/org/{org}/webhooks");
    let made: Value = th
        .client
        .post(
            &base,
            &json!({"url": sink.url, "events": ["card.created"], "description": "CI"}),
        )
        .await
        .created_json();
    let id = made["endpoint"]["id"].as_str().expect("an id").to_owned();
    let secret = made["secret"].as_str().expect("a secret").to_owned();
    assert!(secret.starts_with("whsec_"), "{secret}");
    assert_eq!(made["endpoint"]["enabled"], json!(true));
    assert_eq!(made["endpoint"]["description"], json!("CI"));

    let listed = th.client.get(&base).await;
    listed.check_ok();
    assert!(!listed.text().contains(&secret), "{}", listed.text());
    assert!(!listed.text().contains("secret\""), "{}", listed.text());
    assert_eq!(listed.value()[0]["id"], json!(id));

    let changed: Value = th
        .client
        .patch(
            &format!("{base}/{id}"),
            &json!({"events": ["card.created", "card.deleted"], "description": "CD"}),
        )
        .await
        .ok_json();
    assert_eq!(changed["events"], json!(["card.created", "card.deleted"]));
    assert_eq!(changed["description"], json!("CD"));
    assert_eq!(changed["url"], json!(sink.url));

    let rotated: Value = th
        .client
        .post_empty(&format!("{base}/{id}/rotate-secret"))
        .await
        .ok_json();
    let new_secret = rotated["secret"].as_str().expect("a new secret");
    assert_ne!(new_secret, secret);
    assert!(
        !endpoint_of(&th, &org, &id)
            .await
            .to_string()
            .contains(new_secret)
    );

    // An endpoint of a workspace hears of no member; no endpoint hears of nothing.
    for refused in [
        json!({"url": sink.url, "events": ["member.joined"], "workspaceId": TEST_WORKSPACE_ID}),
        json!({"url": sink.url, "events": []}),
        json!({"url": sink.url, "events": ["card.made"]}),
    ] {
        th.client
            .post(&base, &refused)
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }

    th.client
        .delete(&format!("{base}/{id}"))
        .await
        .check_no_content();
    th.client
        .patch(&format!("{base}/{id}"), &json!({"description": "gone"}))
        .await
        .check_not_found();
    assert_eq!(th.client.get(&base).await.value(), json!([]));
    th.teardown().await;
}

#[tokio::test]
async fn a_delivery_is_signed_with_the_secret_and_names_its_event() {
    let (th, org) = webhooks_server().await;
    let sink = WebhookSink::start().await;
    let (endpoint, secret) = register(
        &th.client,
        &org,
        &sink.url,
        &["card.created"],
        Some(TEST_WORKSPACE_ID),
    )
    .await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
        .await;
    let card: Value = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "A title the receiver is not told"}),
        )
        .await
        .created_json();
    deliver(&th).await;

    let heard = sink.heard();
    assert_eq!(heard.len(), 1, "{heard:?}");
    let posted = &heard[0];
    assert!(signed_with(posted, &secret), "{posted:?}");
    assert!(!signed_with(posted, "whsec_another"), "{posted:?}");
    let body = posted.body();
    assert_eq!(
        posted.headers["fvoci-event-id"].to_str().expect("text"),
        body["id"].as_str().expect("an id")
    );
    assert_eq!(body["type"], json!("card.created"));
    assert_eq!(body["organizationId"], json!(org));
    assert_eq!(body["workspaceId"], json!(TEST_WORKSPACE_ID));
    assert_eq!(body["data"]["cardId"], card["id"]);
    assert_eq!(body["data"]["boardId"], json!(board.id));
    assert!(
        !String::from_utf8_lossy(&posted.raw).contains("A title"),
        "identifiers alone"
    );

    let log = deliveries(&th, &org, &endpoint, "").await;
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0]["state"], json!("delivered"));
    assert_eq!(log[0]["attempts"], json!(1));
    assert_eq!(log[0]["lastStatus"], json!(204));
    assert!(log[0]["lastLatencyMs"].as_i64() >= Some(0), "{log:?}");

    // The test event, signed with the new secret once it is rotated, and with the one it
    // replaced beside it for a day. Asked for twice before it is posted, it is one.
    sink.clear();
    let rotated: Value = th
        .client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/rotate-secret"))
        .await
        .ok_json();
    let tested: Value = th
        .client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/test"))
        .await
        .value();
    let tested_again: Value = th
        .client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/test"))
        .await
        .value();
    assert_eq!(tested_again, tested, "the test still to be posted");
    deliver(&th).await;
    let heard = sink.heard();
    assert_eq!(sink.kinds(), ["webhook.test"]);
    assert_eq!(heard[0].body()["id"], tested["id"]);
    assert_eq!(
        heard[0].body()["createdAt"],
        tested["createdAt"],
        "as it is posted"
    );
    assert!(signed_with(
        &heard[0],
        rotated["secret"].as_str().expect("a secret")
    ));
    assert!(
        signed_with(&heard[0], &secret),
        "the one it replaced, beside it"
    );
    assert_eq!(signatures(&heard[0]).len(), 2, "{heard:?}");
    assert!(!signed_with(&heard[0], "whsec_another"));

    // The log, a page at a time, the newest first.
    let first = deliveries(&th, &org, &endpoint, "?page=0&perPage=1").await;
    let second = deliveries(&th, &org, &endpoint, "?page=1&perPage=1").await;
    assert_eq!(first[0]["eventId"], tested["id"]);
    assert_eq!(first[0]["createdAt"], tested["createdAt"], "as it is kept");
    assert_eq!(second[0]["type"], json!("card.created"));
    th.teardown().await;
}

#[tokio::test]
async fn a_failing_endpoint_is_turned_off_and_its_administrators_told() {
    let th = Setup::local_mode()
        .configure(failing_soon)
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    let sink = WebhookSink::start().await;
    sink.answer(StatusCode::INTERNAL_SERVER_ERROR);
    let (endpoint, _) = register(&th.client, &org, &sink.url, &["card.created"], None).await;
    let tested: Value = th
        .client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/test"))
        .await
        .value();
    let event = tested["id"].as_str().expect("an event").to_owned();
    let asked_at = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("milliseconds");
    deliver(&th).await;
    let log = deliveries(&th, &org, &endpoint, "").await;
    assert_eq!(log[0]["state"], json!("pending"), "{log:?}");
    assert_eq!(log[0]["lastStatus"], json!(500));
    assert_eq!(log[0]["lastError"], json!("status"));
    // Tried again after 30 seconds, less up to a fifth of it.
    let next = log[0]["nextAttemptAt"].as_i64().expect("a next attempt");
    assert!(next >= asked_at + 24_000, "{log:?}");
    deliver(&th).await;
    assert_eq!(sink.heard().len(), 1, "not tried again before its time");

    th.app
        .store()
        .system()
        .make_webhook_deliveries_due(asked_at)
        .await
        .expect("due now");
    deliver(&th).await;
    assert_eq!(sink.heard().len(), 2);
    let turned_off = endpoint_of(&th, &org, &endpoint).await;
    assert_eq!(turned_off["enabled"], json!(false), "{turned_off}");
    assert_eq!(turned_off["disabledReason"], json!("failing"));
    assert_eq!(turned_off["failures"], json!(2));
    fvoci_server::app::tend_notifications(&th.app).await;
    let told: Vec<Notification> = th.client.get("/notifications").await.ok_json();
    let subject = told
        .iter()
        .filter_map(|notification| notification.subject.as_ref())
        .find(|subject| subject.kind == fvoci_model::NotificationKind::WebhookDisabled)
        .unwrap_or_else(|| panic!("the administrator is told: {told:?}"));
    assert_eq!(subject.block_id, endpoint);
    let members: Vec<Notification> = th.client2.get("/notifications").await.ok_json();
    assert!(
        members
            .iter()
            .all(|notification| notification.subject.as_ref().is_none_or(
                |subject| subject.kind != fvoci_model::NotificationKind::WebhookDisabled
            )),
        "a member who does not administer it is not: {members:?}"
    );

    let redeliver = format!("/org/{org}/webhooks/{endpoint}/deliveries/{event}/redeliver");
    th.client
        .post_empty(&redeliver)
        .await
        .check_status(StatusCode::CONFLICT);
    th.client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/test"))
        .await
        .check_status(StatusCode::CONFLICT);

    // Turned on again, its failures forgotten, the delivery asked for again is posted
    // under the same event.
    sink.answer(StatusCode::OK);
    let on: Value = th
        .client
        .patch(
            &format!("/org/{org}/webhooks/{endpoint}"),
            &json!({"enabled": true}),
        )
        .await
        .ok_json();
    assert_eq!(
        (on["enabled"].clone(), on["failures"].clone()),
        (json!(true), json!(0))
    );
    th.client.post_empty(&redeliver).await.check_no_content();
    deliver(&th).await;
    let heard = sink.heard();
    assert_eq!(heard.len(), 3);
    assert_eq!(heard[2].body()["id"], json!(event));
    let log = deliveries(&th, &org, &endpoint, "").await;
    assert_eq!(log[0]["state"], json!("delivered"), "{log:?}");
    assert_eq!(log[0]["attempts"], json!(1), "every try again");
    th.teardown().await;
}

#[tokio::test]
async fn an_address_that_is_not_public_is_refused() {
    let th = Setup::local_mode()
        .configure(|config| {
            config.secret_key = Some(crate::oidc::secret_key());
            config.webhooks.webhook_allow_private_addresses = false;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    for url in [
        "http://hooks.example.com/in",
        "https://127.0.0.1/in",
        "https://169.254.169.254/latest/meta-data",
        "https://10.0.0.8/in",
        "https://[::1]/in",
        "https://[::ffff:127.0.0.1]/in",
        "https://localhost/in",
        "https://user:password@hooks.example.com/in",
    ] {
        let refused = th
            .client
            .post(
                &format!("/org/{org}/webhooks"),
                &json!({"url": url, "events": ["card.created"]}),
            )
            .await;
        refused.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(refused.error_reason(), "webhook_url_refused", "{url}");
        assert!(!refused.text().contains("password"), "{}", refused.text());
    }
    // What is no address at all is refused with the body, before anything is resolved.
    th.client
        .post(
            &format!("/org/{org}/webhooks"),
            &json!({"url": "not a url", "events": ["card.created"]}),
        )
        .await
        .check_status(StatusCode::BAD_REQUEST);
    th.teardown().await;
}

#[tokio::test]
async fn without_the_servers_key_no_endpoint_is_registered() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let org = org_of(&th).await;
    let refused = th
        .client
        .post(
            &format!("/org/{org}/webhooks"),
            &json!({"url": "https://hooks.example.com/in", "events": ["card.created"]}),
        )
        .await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "secret_key_required");
    th.teardown().await;
}

#[tokio::test]
async fn a_member_that_is_null_is_refused() {
    let (th, org) = webhooks_server().await;
    let new = json!({"url": "http://127.0.0.1:9/in", "events": ["card.created"]});
    let mut with_null = new.clone();
    with_null["workspaceId"] = Value::Null;
    th.client
        .post(&format!("/org/{org}/webhooks"), &with_null)
        .await
        .check_status(StatusCode::BAD_REQUEST);
    let made: Value = th
        .client
        .post(&format!("/org/{org}/webhooks"), &new)
        .await
        .created_json();
    let endpoint = made["endpoint"]["id"].as_str().expect("an identifier");
    for member in ["url", "description", "events", "enabled"] {
        th.client
            .patch(
                &format!("/org/{org}/webhooks/{endpoint}"),
                &json!({member: null}),
            )
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        endpoint_of(&th, &org, endpoint).await["enabled"],
        json!(true)
    );
    th.teardown().await;
}

/// A NUL, which no text of the database holds, is refused in the address and in the
/// description, whether registered or changed: never a server's error.
#[tokio::test]
async fn a_nul_character_is_refused() {
    let (th, org) = webhooks_server().await;
    let path = format!("/org/{org}/webhooks");
    for body in [
        json!({"url": "http://127.0.0.1:9/in\0", "events": ["card.created"]}),
        json!({"url": "http://127.0.0.1:9/in", "description": "a\0b", "events": ["card.created"]}),
    ] {
        th.client
            .post(&path, &body)
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }
    let new = json!({"url": "http://127.0.0.1:9/in", "events": ["card.created"]});
    let made: Value = th.client.post(&path, &new).await.created_json();
    let endpoint = made["endpoint"]["id"].as_str().expect("an identifier");
    for patch in [
        json!({"url": "http://127.0.0.1:9/in\0"}),
        json!({"description": "a\0b"}),
    ] {
        th.client
            .patch(&format!("{path}/{endpoint}"), &patch)
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }
    th.teardown().await;
}

/// A server told to stop leaves the posts under way at once: a receiver that takes a
/// post and never answers holds up no shutdown for the post's minute.
#[tokio::test]
async fn a_receiver_that_does_not_answer_holds_up_no_shutdown() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let url = format!("http://{}/in", listener.local_addr().expect("an address"));
    let (reached, mut posted) = tokio::sync::mpsc::channel(1);
    let receiver = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((connection, _)) = listener.accept().await {
            held.push(connection);
            let _ = reached.try_send(());
        }
    });
    let th = Setup::local_mode()
        .configure(|config| {
            with_webhooks(config);
            config.webhooks.webhooks_by_hand = false;
            config.webhooks.webhook_timeout_seconds = 60;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    register(&th.client, &org, &url, &["card.created"], None).await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
        .await;
    th.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "c"}),
        )
        .await
        .check_created();
    let reached = tokio::time::timeout(std::time::Duration::from_secs(30), posted.recv());
    assert_eq!(reached.await, Ok(Some(())), "the post is under way");

    let started = std::time::Instant::now();
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(30), th.teardown()).await;
    let took = started.elapsed();
    receiver.abort();
    assert!(stopped.is_ok(), "the server stops at once, not in {took:?}");
}

/// An endpoint that answers in time, but slowly, holds up its own deliveries alone:
/// no more than two of its posts are under way, and the other endpoint's deliveries,
/// noted after its whole backlog, are posted while its first two wait, one taking the
/// place of another as it ends. (Its backlog is more than the posts under way at once:
/// in the order they are due, the other endpoint's would wait for it.)
#[tokio::test]
async fn a_slow_endpoint_holds_up_its_own_deliveries_alone() {
    let (th, org) = webhooks_server().await;
    let slow = WebhookSink::holding().await;
    let fast = WebhookSink::start().await;
    register(&th.client, &org, &slow.url, &["card.created"], None).await;
    register(&th.client, &org, &fast.url, &["card.deleted"], None).await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
        .await;
    let mut cards = Vec::new();
    for n in 0..17 {
        let card: Value = th
            .client
            .post(
                &format!("{TEST_WS}/boards/{}/cards", board.id),
                &json!({"title": format!("card {n}")}),
            )
            .await
            .created_json();
        cards.push(card["id"].as_str().expect("an id").to_owned());
    }
    th.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards/batch-delete", board.id),
            &json!({ "cardIds": cards[..4] }),
        )
        .await
        .check_no_content();
    let watched = async {
        // The slow endpoint's two places are held: the fast one's posts go beside them.
        slow.hears(2).await;
        fast.hears(4).await;
        assert_eq!(
            slow.heard().len(),
            2,
            "two posts to the slow endpoint at once"
        );
        // One answered, the next takes its place, and no more.
        slow.release(1);
        slow.hears(3).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(slow.heard().len(), 3, "still two at once");
        slow.release(17);
    };
    tokio::join!(deliver(&th), watched);
    assert_eq!((slow.heard().len(), fast.heard().len()), (17, 4));
    th.teardown().await;
}

/// A run that loses the lock of the server while it posts leaves the posts under way,
/// and says it did not do its work: whoever waits for it is not told it did.
#[tokio::test]
async fn a_run_that_loses_the_lock_while_it_posts_did_not_do_its_work() {
    let (th, org) = webhooks_server().await;
    let slow = WebhookSink::holding().await;
    register(&th.client, &org, &slow.url, &["card.created"], None).await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
        .await;
    th.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "c"}),
        )
        .await
        .check_created();
    let app = th.app.clone();
    let tending = tokio::spawn(async move { fvoci_server::app::tend_webhooks(&app).await });
    slow.hears(1).await;
    let cut = th
        .app
        .store()
        .execute_unchecked(
            // Of this test's database alone, as `server_lock` cuts it.
            "SELECT pg_terminate_backend(pid) FROM pg_locks WHERE locktype = 'advisory' \
             AND database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
             AND classid = 1719037795::oid AND objid = hashtext(current_schema())::oid",
        )
        .await
        .expect("the lock's connection is cut");
    assert_eq!(cut, 1);
    let tended = tokio::time::timeout(std::time::Duration::from_secs(30), tending)
        .await
        .expect("the run leaves the post")
        .expect("the run ends");
    assert!(!tended, "a run that lost the lock did not do all its work");
    slow.release(1);
    let served = th.stop().await;
    assert!(
        format!("{:#}", served.expect_err("the server went down")).contains("lock"),
        "the server went down for its lock"
    );
}

/// An organization asks for no more deliveries again than are posted a few at a time:
/// past 100 asked for again and not yet settled, it is told to wait (429).
#[tokio::test]
async fn an_organization_asks_again_for_so_many_deliveries_at_once() {
    let (th, org) = webhooks_server().await;
    let sink = WebhookSink::start().await;
    let (endpoint, _) = register(&th.client, &org, &sink.url, &["card.created"], None).await;
    let tested: Value = th
        .client
        .post_empty(&format!("/org/{org}/webhooks/{endpoint}/test"))
        .await
        .value();
    deliver(&th).await;
    // A hundred asked for again before, due tomorrow.
    th.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "INSERT INTO webhook_deliveries (org_id, endpoint_id, event_id, event_type, \
             board_id, card_id, created_at, due_at, attempts, claim) \
             SELECT '{org}', '{endpoint}', gen_random_uuid(), 'card.created', \
             gen_random_uuid(), gen_random_uuid(), now(), now() + interval '1 day', 0, 1 \
             FROM generate_series(1, 100)"
        ))
        .await
        .expect("asked for before");
    let event = tested["id"].as_str().expect("the test event");
    let redeliver = format!("/org/{org}/webhooks/{endpoint}/deliveries/{event}/redeliver");
    let refused = th.client.post_empty(&redeliver).await;
    refused.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.error_reason(), "webhook_redeliveries_pending");
    assert_eq!(refused.header("retry-after"), "30");
    th.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "DELETE FROM webhook_deliveries WHERE endpoint_id = '{endpoint}' \
             AND event_id <> '{event}' AND event_id IN (SELECT event_id \
             FROM webhook_deliveries WHERE endpoint_id = '{endpoint}' \
             AND event_id <> '{event}' LIMIT 1)"
        ))
        .await
        .expect("one of them settled");
    th.client.post_empty(&redeliver).await.check_no_content();
    th.teardown().await;
}

/// A test asked for again while another test of the endpoint is still to be posted is
/// refused with 409 `webhook_test_pending` (an endpoint has one at most), and asked for
/// again once that one went.
#[tokio::test]
async fn a_test_is_asked_for_again_once_no_other_is_still_to_be_posted() {
    let (th, org) = webhooks_server().await;
    let sink = WebhookSink::start().await;
    let (endpoint, _) = register(&th.client, &org, &sink.url, &["card.created"], None).await;
    let test = format!("/org/{org}/webhooks/{endpoint}/test");
    let first: Value = th.client.post_empty(&test).await.value();
    deliver(&th).await;
    let second: Value = th.client.post_empty(&test).await.value();
    assert_ne!(second["id"], first["id"]);
    let event = first["id"].as_str().expect("the first test");
    let again = format!("/org/{org}/webhooks/{endpoint}/deliveries/{event}/redeliver");
    let refused = th.client.post_empty(&again).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "webhook_test_pending");

    deliver(&th).await;
    th.client.post_empty(&again).await.check_no_content();
    deliver(&th).await;
    let ids: Vec<String> = sink.heard().iter().map(|heard| heard.event().id).collect();
    assert_eq!(ids, [event, second["id"].as_str().expect("an id"), event]);
    th.teardown().await;
}
