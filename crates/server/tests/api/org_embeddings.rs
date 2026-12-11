//! The embeddings of an organization over the API (`/org/{orgId}/embeddings`), with the
//! tests' fake embedding service: what they say, a change of them refused where its plan
//! does not let it, where its endpoint is no address the server may reach, or where a key
//! is not one; a key never answered, and kept only for where it was given; a try of where
//! the text goes now; and a change resolved at the job's next run.
//!
//! No provider of the internet is ever given a key here: an organization's own endpoint
//! is under `.invalid`, which no name resolves in, and the tests sweep by hand. What a
//! name resolves to, and where a redirect leads, are the guard's to refuse at each call,
//! and its tests answer for them (`egress`, `search::embed::tests`).

use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::new_card;
use crate::embedding_job::{a_board, until_quiet};
use crate::fake_embedder::FakeEmbedder;
use crate::oidc::{org_of, secret_key};
use crate::plans::set_plan;

/// An endpoint of the organization's own, which no name resolves.
const ENDPOINT: &str = "https://embed.invalid/v1/embeddings";

/// Whether the organizations' plans bound them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plans {
    /// Every capability is theirs.
    Open,
    /// Their plans bound them (`crate::plans::on`).
    Bound,
}

/// A server of the fake's embeddings that can seal a key, its plans as `plans` says.
async fn started(fake: &FakeEmbedder, plans: Plans) -> TestServer {
    Setup::local_mode()
        .configure(move |config| {
            config.secret_key = Some(secret_key());
            if plans == Plans::Bound {
                crate::plans::on(config);
            }
        })
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await
}

/// The path of the embeddings of `ts`'s organization.
async fn path_of(ts: &TestServer) -> String {
    format!("/org/{}/embeddings", org_of(ts).await)
}

/// What `client` is answered with for `change`, which must be taken.
async fn put(client: &Client, path: &str, change: &Value) -> Value {
    client.put(path, change).await.ok_json()
}

#[tokio::test]
async fn the_settings_say_where_the_text_goes_and_keep_a_key_only_for_where_it_was_given() {
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Open).await;
    let path = path_of(&ts).await;
    let view: Value = ts.client.get(&path).await.ok_json();
    assert_eq!(view["provider"], "hosted");
    assert_eq!(view["serving"], "platform", "{view}");
    assert_eq!(
        view["providers"],
        json!(["hosted", "openai", "gemini", "voyage", "custom"])
    );
    assert_eq!(view["canEnforcePrivate"], true);
    assert_eq!(view["hasApiKey"], false);

    let given =
        json!({"provider": "custom", "endpoint": ENDPOINT, "apiKey": "sk-own-test-key-7a1f"});
    let answer = ts.client.put(&path, &given).await;
    assert!(
        !answer.text().contains("sk-own-test-key"),
        "{}",
        answer.text()
    );
    let view: Value = answer.ok_json();
    assert_eq!(
        (&view["hasApiKey"], &view["keyHint"], &view["serving"]),
        (&json!(true), &json!("…7a1f"), &json!("own")),
        "{view}"
    );
    let plain = ts
        .app
        .store()
        .system()
        .count_rows("org_embeddings WHERE api_key_sealed LIKE '%sk-own-key%'")
        .await
        .expect("the rows are counted");
    assert_eq!(plain, 0, "the key is kept sealed");

    let view = put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": ENDPOINT, "model": "bge-m3"}),
    )
    .await;
    assert_eq!(
        (&view["hasApiKey"], &view["model"]),
        (&json!(true), &json!("bge-m3")),
        "kept: {view}"
    );
    let elsewhere =
        json!({"provider": "custom", "endpoint": "https://other.invalid/v1/embeddings"});
    let view = put(&ts.client, &path, &elsewhere).await;
    assert_eq!(
        (&view["hasApiKey"], &view["keyHint"]),
        (&json!(false), &json!("")),
        "another endpoint: {view}"
    );

    put(&ts.client, &path, &given).await;
    let view = put(&ts.client, &path, &json!({"provider": "openai"})).await;
    assert_eq!(view["hasApiKey"], false, "another provider: {view}");
    assert_eq!(
        (&view["serving"], &view["whyNone"]),
        (&json!("none"), &json!("no_key"))
    );

    put(&ts.client, &path, &given).await;
    let view = put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": ENDPOINT, "clearApiKey": true}),
    )
    .await;
    assert_eq!(view["hasApiKey"], false, "cleared: {view}");
    let view = put(&ts.client, &path, &json!({"provider": "hosted"})).await;
    assert_eq!(view["serving"], "platform", "{view}");
}

#[tokio::test]
async fn an_endpoint_the_server_may_not_reach_is_refused_and_nothing_is_stored() {
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Open).await;
    let path = path_of(&ts).await;
    put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": ENDPOINT}),
    )
    .await;
    for endpoint in [
        "https://169.254.169.254/latest/meta-data",
        "https://127.0.0.1/v1/embeddings",
        "https://2130706433/v1/embeddings",
        "https://[::1]/v1/embeddings",
        "https://10.0.0.7/v1/embeddings",
        "https://172.16.0.1/v1/embeddings",
        "https://192.168.0.1/v1/embeddings",
        "https://100.64.0.1/v1/embeddings",
        "https://0.0.0.0/v1/embeddings",
        "https://[fe80::1]/v1/embeddings",
        "https://[fd00::1]/v1/embeddings",
        "https://[::ffff:127.0.0.1]/v1/embeddings",
        "https://[::ffff:169.254.169.254]/v1/embeddings",
        "https://fvoci-pg/v1/embeddings",
        "https://localhost/v1/embeddings",
        "http://embed.invalid/v1/embeddings",
        "https://user:secret@embed.invalid/v1/embeddings",
        "https://embed.invalid/v1/embeddings?to=127.0.0.1",
        "https://embed.invalid/v1/embeddings#fragment",
    ] {
        let answer = ts
            .client
            .put(&path, &json!({"provider": "custom", "endpoint": endpoint}))
            .await;
        assert_eq!(
            answer.status,
            StatusCode::BAD_REQUEST,
            "{endpoint}: {}",
            answer.text()
        );
    }
    let view: Value = ts.client.get(&path).await.ok_json();
    assert_eq!(view["endpoint"], ENDPOINT, "{view}");

    for (change, said) in [
        (json!({"provider": "custom"}), "no endpoint"),
        (
            json!({"provider": "openai", "endpoint": ENDPOINT}),
            "an endpoint not custom's",
        ),
        (
            json!({"provider": "hosted", "apiKey": "sk-hosted-3c3c"}),
            "a key of hosted",
        ),
        (
            json!({"provider": "hosted", "model": "e5-other"}),
            "a model of hosted",
        ),
        (
            json!({"provider": "openai", "apiKey": "sk-both-4d4d", "clearApiKey": true}),
            "both",
        ),
        (
            json!({"provider": "openai", "apiKey": "sk with spaces 5e5e"}),
            "not a key",
        ),
        (
            json!({"provider": "openai", "apiKye": "sk-misspelt-6f6f"}),
            "an unknown member",
        ),
        (
            json!({"provider": "openai", "privateOnly": "sk-typed-7a7a"}),
            "a mistyped member",
        ),
    ] {
        let answer = ts.client.put(&path, &change).await;
        assert_eq!(
            answer.status,
            StatusCode::BAD_REQUEST,
            "{said}: {}",
            answer.text()
        );
        for key in ["sk-hosted", "sk-both", "sk with", "sk-misspelt", "sk-typed"] {
            assert!(!answer.text().contains(key), "{said}: {}", answer.text());
        }
    }
}

#[tokio::test]
async fn what_the_plan_does_not_let_it_choose_is_refused_by_its_capability() {
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Bound).await;
    set_plan(&ts, "can_use_hosted_embeddings", "true").await;
    set_plan(&ts, "can_use_byok_embeddings", "false").await;
    set_plan(&ts, "can_enforce_private_embeddings", "false").await;
    let path = path_of(&ts).await;
    let view: Value = ts.client.get(&path).await.ok_json();
    assert_eq!(
        (&view["providers"], &view["canEnforcePrivate"]),
        (&json!(["hosted"]), &json!(false)),
        "{view}"
    );
    for (change, capability) in [
        (json!({"provider": "openai"}), "can_use_byok_embeddings"),
        (
            json!({"provider": "custom", "endpoint": ENDPOINT}),
            "can_use_byok_embeddings",
        ),
        (
            json!({"provider": "hosted", "privateOnly": true}),
            "can_enforce_private_embeddings",
        ),
    ] {
        let answer = ts.client.put(&path, &change).await;
        answer.check_status(StatusCode::FORBIDDEN);
        let problem = answer.check_problem();
        assert_eq!(
            (&problem["reason"], &problem["capability"]),
            (&json!("plan_limit"), &json!(capability)),
            "{problem}"
        );
    }
    put(&ts.client, &path, &json!({"provider": "hosted"})).await;
}

#[tokio::test]
async fn a_try_asks_where_the_text_goes_now_and_says_how_it_went() {
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Open).await;
    let path = path_of(&ts).await;
    let test = format!("{path}/test");
    let heard = fake.heard().len();
    let tried: Value = ts.client.post(&test, &json!({})).await.ok_json();
    assert_eq!(tried["outcome"], "ok", "{tried}");
    assert!(
        tried["model"]
            .as_str()
            .is_some_and(|model| model.starts_with("hosted:")),
        "{tried}"
    );
    let asked = fake.heard();
    assert_eq!(asked.len(), heard + 1, "one text: {asked:?}");
    assert!(
        asked.last().is_some_and(|text| text.contains("fvoci")),
        "{asked:?}"
    );

    fake.fail_with(Some(503));
    let tried: Value = ts.client.post(&test, &json!({})).await.ok_json();
    assert_eq!(tried["outcome"], "provider_failed", "{tried}");
    fake.fail_with(None);

    put(
        &ts.client,
        &path,
        &json!({"provider": "hosted", "privateOnly": true}),
    )
    .await;
    let heard = fake.heard().len();
    let tried: Value = ts.client.post(&test, &json!({})).await.ok_json();
    assert_eq!(
        (&tried["outcome"], &tried["model"]),
        (&json!("private_only"), &Value::Null)
    );
    assert_eq!(fake.heard().len(), heard, "nothing was sent");
}

#[tokio::test]
async fn a_change_is_resolved_at_the_next_run_of_the_job() {
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Open).await;
    let path = path_of(&ts).await;
    let board = a_board(&ts.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&ts.client, &board, "Refund terms", "within seven days").await;
    until_quiet(&ts).await;
    let view: Value = ts.client.get(&path).await.ok_json();
    assert!(
        view["activeModel"]
            .as_str()
            .is_some_and(|model| model.starts_with("hosted:")),
        "{view}"
    );
    assert!(
        view["progress"]["embeddedChunks"].as_i64() > Some(0),
        "{view}"
    );

    put(
        &ts.client,
        &path,
        &json!({"provider": "hosted", "privateOnly": true}),
    )
    .await;
    until_quiet(&ts).await;
    let view: Value = ts.client.get(&path).await.ok_json();
    assert_eq!(
        (&view["activeModel"], &view["serving"], &view["whyNone"]),
        (&Value::Null, &json!("none"), &json!("private_only")),
        "{view}"
    );
}

#[tokio::test]
async fn expired_pause_hidden_whitespace_endpoint_trimmed_short_key_masked_and_save_resets_breaker()
{
    let fake = FakeEmbedder::start().await;
    let ts = started(&fake, Plans::Open).await;
    let org_id = org_of(&ts).await;
    let path = format!("/org/{org_id}/embeddings");
    let test = format!("{path}/test");

    // 1. Short custom key hint is only "…" (never discloses the key); expanded Unicode URL > 512 is 400.
    let short = put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": ENDPOINT, "apiKey": "abcd"}),
    )
    .await;
    assert_eq!(
        short["keyHint"], "…",
        "short key must not leak in hint: {short}"
    );
    let unicode_long = format!("https://embed.invalid/{}", "가".repeat(60));
    let bad_url = ts
        .client
        .put(
            &path,
            &json!({"provider": "custom", "endpoint": unicode_long}),
        )
        .await;
    assert_eq!(bad_url.status, StatusCode::BAD_REQUEST);

    // 2. Whitespace-only endpoint on non-custom provider is treated as unset.
    let trimmed = put(
        &ts.client,
        &path,
        &json!({"provider": "openai", "endpoint": "   "}),
    )
    .await;
    assert_eq!(trimmed["provider"], "openai", "{trimmed}");

    // 3. Expired pause in DB is omitted from GET /org/{orgId}/embeddings.
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE org_embeddings SET paused_until = now() - interval '1 minute', \
             pause_reason = 'provider_error' WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("expired pause");
    let view: Value = ts.client.get(&path).await.ok_json();
    assert_eq!(
        (&view["pausedUntil"], &view["pauseReason"]),
        (&Value::Null, &Value::Null),
        "expired pause must not be returned: {view}"
    );

    // 4. Tripping the org query-lane breaker is reset immediately upon PUT save.
    put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": ENDPOINT}),
    )
    .await;
    for _ in 0..3 {
        let tried: Value = ts.client.post(&test, &json!({})).await.ok_json();
        assert_eq!(tried["outcome"], "provider_failed", "{tried}");
    }
    let open: Value = ts.client.post(&test, &json!({})).await.ok_json();
    assert_eq!(open["outcome"], "breaker_open", "breaker opened: {open}");

    // Save a new custom endpoint: breaker must reset so the next test actually attempts the call.
    put(
        &ts.client,
        &path,
        &json!({"provider": "custom", "endpoint": "https://other.invalid/v1/embeddings"}),
    )
    .await;
    let after_save: Value = ts.client.post(&test, &json!({})).await.ok_json();
    assert_ne!(
        after_save["outcome"], "breaker_open",
        "saving settings must reset the org breaker: {after_save}"
    );
}
