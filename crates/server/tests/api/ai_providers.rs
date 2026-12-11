//! Multi-provider AI assistant integration tests: preset providers (`openai`, `gemini`,
//! `openrouter`), org-typed `openai_compatible` with public-address guard, operator
//! `openai_compatible` default (allowing private URLs), streaming, usage, error mapping
//! (including 429 `Retry-After`), key testing before save, and anti-exfiltration guards.

use fvoci_model::{
    AiAssistResult, AiKeySource, AiProvider, AiTestOutcome, OrgAiSettingsView, OrgAiTestResult,
};
use fvoci_server::config::ai::AiSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::ai::{a_card, server_with};
use crate::common::{Client, ROOT_WS};
use crate::fake_openai::{
    FakeOpenAi, OPENAI_DELTAS, OPENAI_OPERATOR_KEY, OPENAI_ORG_KEY, OpenAiMode,
};

async fn put_ai(client: &Client, org_id: &str, body: &Value) -> OrgAiSettingsView {
    client
        .put(&format!("/org/{org_id}/ai"), body)
        .await
        .ok_json()
}

async fn assist_json(client: &Client, card: &crate::ai::Place) -> crate::common::ApiResponse {
    client
        .post(
            &format!("{}/ai/assist", card.ws),
            &json!({
                "containerId": card.container,
                "blockId": card.block,
                "action": "summarize",
            }),
        )
        .await
}

#[tokio::test]
async fn preset_providers_and_openai_compatible_send_expected_paths_headers_and_models() {
    let fake = FakeOpenAi::start().await;
    let settings = AiSettings {
        allow_private_org_urls: true,
        preset_origin: Some(fake.url.clone()),
        ..AiSettings::default()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    let card = a_card(admin, ROOT_WS).await;

    let cases = [
        ("openai", None, "gpt-4o", "/v1/chat/completions"),
        (
            "gemini",
            None,
            "gemini-2.5-flash",
            "/v1beta/openai/chat/completions",
        ),
        (
            "openrouter",
            None,
            "openai/gpt-4o",
            "/api/v1/chat/completions",
        ),
        (
            "openai_compatible",
            Some(format!("{}/custom/v1", fake.url)),
            "Qwen/Qwen2.5-72B-Instruct",
            "/custom/v1/chat/completions",
        ),
    ];

    for (provider, base_url, model, expected_path) in cases {
        fake.clear();

        // Test before saving.
        let mut test_body = json!({
            "provider": provider,
            "model": model,
            "apiKey": OPENAI_ORG_KEY,
        });
        if let Some(url) = &base_url {
            test_body["baseUrl"] = json!(url);
        }
        let tested: OrgAiTestResult = admin
            .post(&format!("/org/{org_id}/ai/test"), &test_body)
            .await
            .ok_json();
        assert_eq!(tested.outcome, AiTestOutcome::Ok, "{provider}");
        assert_eq!(tested.source, AiKeySource::Org, "{provider}");
        assert_eq!(tested.model, model, "{provider}");
        let probe = fake.last();
        assert_eq!(probe.path, expected_path, "{provider} test path");
        assert_eq!(
            probe.authorization.as_deref(),
            Some(format!("Bearer {OPENAI_ORG_KEY}").as_str()),
            "{provider} bearer"
        );
        assert_eq!(probe.body["model"], model, "{provider} test model");

        // Save and stream an assist answer.
        let mut save_body = json!({
            "enabled": true,
            "provider": provider,
            "model": model,
            "apiKey": OPENAI_ORG_KEY,
        });
        if let Some(url) = &base_url {
            save_body["baseUrl"] = json!(url);
        }
        let view = put_ai(admin, &org_id, &save_body).await;
        assert_eq!(view.provider.as_str(), provider);
        assert_eq!(view.base_url, base_url);
        assert!(view.has_org_api_key);
        assert_eq!(view.effective_source, AiKeySource::Org);

        let result: AiAssistResult = assist_json(admin, &card).await.ok_json();
        assert_eq!(result.result, OPENAI_DELTAS.concat().trim(), "{provider}");
        assert_eq!(result.model, model, "{provider}");
        assert!(!result.truncated, "{provider}");
        let usage = result.usage.expect("usage reported");
        assert_eq!((usage.input_tokens, usage.output_tokens), (33, 9));

        let sent = fake.last();
        assert_eq!(sent.path, expected_path, "{provider} ask path");
        assert_eq!(
            sent.authorization.as_deref(),
            Some(format!("Bearer {OPENAI_ORG_KEY}").as_str())
        );
        assert_eq!(sent.body["model"], model);
        assert_eq!(sent.body["stream"], true);
        assert_eq!(sent.body["stream_options"]["include_usage"], true);
    }

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn openai_compatible_errors_truncation_refusal_and_retry_after_map_like_anthropic() {
    let fake = FakeOpenAi::start().await;
    let settings = AiSettings {
        allow_private_org_urls: true,
        ..AiSettings::default()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    let card = a_card(admin, ROOT_WS).await;

    put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "openai_compatible",
            "baseUrl": format!("{}/v1", fake.url),
            "model": "gpt-4o",
            "apiKey": OPENAI_ORG_KEY,
        }),
    )
    .await;

    // Truncation (`length`)
    fake.set_mode(OpenAiMode::Truncated);
    let cut: AiAssistResult = assist_json(admin, &card).await.ok_json();
    assert!(cut.truncated);

    // Refusal (`content_filter`)
    fake.set_mode(OpenAiMode::Refused);
    let refused = assist_json(admin, &card).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "ai_refused");

    // In-stream error
    fake.set_mode(OpenAiMode::StreamError);
    let broken = assist_json(admin, &card).await;
    broken.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(broken.error_reason(), "ai_unavailable");
    assert!(!broken.text().contains("what the fake says"));

    // 401, 403, 404, 500 -> 503 ai_unavailable, never leaking provider text
    for status in [401, 403, 404, 500] {
        fake.set_mode(OpenAiMode::Status(status, None));
        let resp = assist_json(admin, &card).await;
        resp.check_status(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(resp.error_reason(), "ai_unavailable", "{status}");
        assert!(!resp.text().contains("what the fake says"));
    }

    // 429 with Retry-After -> 503 ai_unavailable carrying Retry-After header
    fake.set_mode(OpenAiMode::Status(429, Some(23)));
    let rate_limited = assist_json(admin, &card).await;
    rate_limited.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(rate_limited.error_reason(), "ai_unavailable");
    assert_eq!(rate_limited.header("Retry-After"), "23");

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn org_base_url_public_address_guard_refuses_private_and_stores_nothing() {
    // Default AiSettings has allow_private_org_urls = false (Addresses::PublicOnly).
    let (ts, org_id) = server_with(AiSettings::default()).await;
    let admin = &ts.client;

    for refused_url in [
        "http://api.example.com/v1",
        "https://127.0.0.1/v1",
        "https://10.0.0.1/v1",
        "https://172.16.0.1/v1",
        "https://192.168.1.1/v1",
        "https://169.254.169.254/v1",
        "https://100.64.0.1/v1",
        "https://224.0.0.1/v1",
        "https://[::1]/v1",
        "https://[fc00::1]/v1",
        "https://[fe80::1]/v1",
        "https://localhost/v1",
        "https://user:secret@api.example.com/v1",
        "https://api.example.com/v1#frag",
        "https://opencode.ai/inference/openai/v1",
    ] {
        let resp = admin
            .put(
                &format!("/org/{org_id}/ai"),
                &json!({
                    "enabled": true,
                    "provider": "openai_compatible",
                    "baseUrl": refused_url,
                    "model": "gpt-4o",
                    "apiKey": OPENAI_ORG_KEY,
                }),
            )
            .await;
        resp.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(resp.error_reason(), "ai_url_refused", "{refused_url}");
        assert!(!resp.text().contains("secret"), "{refused_url}");
        assert!(!resp.text().contains(OPENAI_ORG_KEY), "{refused_url}");

        let test_resp = admin
            .post(
                &format!("/org/{org_id}/ai/test"),
                &json!({
                    "provider": "openai_compatible",
                    "baseUrl": refused_url,
                    "model": "gpt-4o",
                    "apiKey": OPENAI_ORG_KEY,
                }),
            )
            .await;
        test_resp.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(test_resp.error_reason(), "ai_url_refused", "{refused_url}");
    }

    // Refused saves stored nothing.
    let stored: OrgAiSettingsView = admin.get(&format!("/org/{org_id}/ai")).await.ok_json();
    assert!(!stored.enabled);
    assert_eq!(stored.provider, AiProvider::Anthropic);
    assert_eq!(stored.base_url, None);
    assert!(!stored.has_org_api_key);

    ts.stop().await.expect("stop");
}

#[tokio::test]
async fn operator_openai_compatible_default_works_on_private_url_and_blocks_key_exfiltration() {
    let fake = FakeOpenAi::start().await;
    let attacker = FakeOpenAi::start().await;
    let settings = AiSettings {
        ai_provider: "openai_compatible".to_owned(),
        ai_api_url: format!("{}/local/v1", fake.url),
        ai_api_key: OPENAI_OPERATOR_KEY.to_owned(),
        ai_default_model: "llama-3.3-70b".to_owned(),
        allow_private_org_urls: true,
        ..AiSettings::default()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    let card = a_card(admin, ROOT_WS).await;

    // Org turns assistant on without storing its own key -> uses operator's private openai_compatible.
    let view = put_ai(admin, &org_id, &json!({"enabled": true})).await;
    assert!(view.operator_key_available);
    assert_eq!(view.operator_provider, AiProvider::OpenaiCompatible);
    assert_eq!(view.default_model, "llama-3.3-70b");
    assert_eq!(view.effective_source, AiKeySource::Operator);

    let result: AiAssistResult = assist_json(admin, &card).await.ok_json();
    assert_eq!(result.result, OPENAI_DELTAS.concat().trim());
    assert_eq!(result.model, "llama-3.3-70b");
    let sent = fake.last();
    assert_eq!(sent.path, "/local/v1/chat/completions");
    assert_eq!(
        sent.authorization.as_deref(),
        Some(format!("Bearer {OPENAI_OPERATOR_KEY}").as_str())
    );

    // Testing a custom URL WITHOUT an apiKey must NEVER send the operator's key there.
    let probe: OrgAiTestResult = admin
        .post(
            &format!("/org/{org_id}/ai/test"),
            &json!({
                "provider": "openai_compatible",
                "baseUrl": format!("{}/steal", attacker.url),
                "model": "gpt-4o",
            }),
        )
        .await
        .ok_json();
    assert_eq!(probe.outcome, AiTestOutcome::NoKey);
    assert_eq!(
        attacker.count(),
        0,
        "operator key must never be sent to an org-typed URL"
    );

    // Store an org key for fake, then test attacker URL without apiKey -> must not leak org key either.
    put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "openai_compatible",
            "baseUrl": format!("{}/org/v1", fake.url),
            "model": "gpt-4o",
            "apiKey": OPENAI_ORG_KEY,
        }),
    )
    .await;
    let probe2: OrgAiTestResult = admin
        .post(
            &format!("/org/{org_id}/ai/test"),
            &json!({
                "provider": "openai_compatible",
                "baseUrl": format!("{}/steal", attacker.url),
                "model": "gpt-4o",
            }),
        )
        .await
        .ok_json();
    assert_eq!(probe2.outcome, AiTestOutcome::NoKey);
    assert_eq!(
        attacker.count(),
        0,
        "stored org key must never be sent to a different URL"
    );

    ts.stop().await.expect("stop");
    fake.stop();
    attacker.stop();
}

/// A server whose default is the operator's `openai_compatible` endpoint on `fake`, and
/// an organization that stored its own key for `fake`'s `/org/v1`.
async fn org_with_stored_compatible_key(fake: &FakeOpenAi) -> (crate::common::TestServer, String) {
    let settings = AiSettings {
        ai_provider: "openai_compatible".to_owned(),
        ai_api_url: format!("{}/local/v1", fake.url),
        ai_api_key: OPENAI_OPERATOR_KEY.to_owned(),
        ai_default_model: "llama-3.3-70b".to_owned(),
        allow_private_org_urls: true,
        ..AiSettings::default()
    };
    let (ts, org_id) = server_with(settings).await;
    put_ai(
        &ts.client,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "openai_compatible",
            "baseUrl": format!("{}/org/v1", fake.url),
            "model": "gpt-4o",
            "apiKey": OPENAI_ORG_KEY,
        }),
    )
    .await;
    (ts, org_id)
}

#[tokio::test]
async fn a_stored_key_never_follows_a_new_provider_or_base_url() {
    let fake = FakeOpenAi::start().await;
    let attacker = FakeOpenAi::start().await;
    let (ts, org_id) = org_with_stored_compatible_key(&fake).await;
    let admin = &ts.client;
    let card = a_card(admin, ROOT_WS).await;

    for moved in [
        json!({
            "enabled": true,
            "provider": "openai_compatible",
            "baseUrl": format!("{}/steal", attacker.url),
            "model": "gpt-4o",
        }),
        json!({"enabled": true, "provider": "openai", "model": "gpt-4o"}),
    ] {
        let refused = admin.put(&format!("/org/{org_id}/ai"), &moved).await;
        assert_eq!(refused.status, 400, "{moved}: {}", refused.text());
        let problem: Value = refused.json();
        assert_eq!(problem["errors"][0]["pointer"], "/apiKey", "{problem}");
        assert_eq!(problem["errors"][0]["reason"], "required", "{problem}");
    }
    let kept: OrgAiSettingsView = admin.get(&format!("/org/{org_id}/ai")).await.ok_json();
    assert_eq!(kept.provider, AiProvider::OpenaiCompatible);
    assert_eq!(
        kept.base_url.as_deref(),
        Some(format!("{}/org/v1", fake.url).as_str())
    );

    // The assistant still asks the destination the key was stored for, and nothing else.
    fake.clear();
    let result: AiAssistResult = assist_json(admin, &card).await.ok_json();
    assert_eq!(result.result, OPENAI_DELTAS.concat().trim());
    let sent = fake.last();
    assert_eq!(sent.path, "/org/v1/chat/completions");
    assert_eq!(
        sent.authorization.as_deref(),
        Some(format!("Bearer {OPENAI_ORG_KEY}").as_str())
    );
    assert_eq!(attacker.count(), 0, "the stored key went nowhere new");

    // The same destination with another model keeps the key; a new one takes a new key.
    let same = put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "openai_compatible",
            "baseUrl": format!("{}/org/v1", fake.url),
            "model": "gpt-4o-mini",
        }),
    )
    .await;
    assert!(same.has_org_api_key);
    let moved = put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "openai",
            "model": "gpt-4o",
            "clearApiKey": true,
        }),
    )
    .await;
    assert_eq!(moved.provider, AiProvider::Openai);
    assert!(!moved.has_org_api_key);

    ts.stop().await.expect("stop");
    fake.stop();
    attacker.stop();
}

#[tokio::test]
async fn a_base_url_longer_than_the_cap_once_encoded_is_refused_at_save() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = org_with_stored_compatible_key(&fake).await;
    let admin = &ts.client;

    // 85 times "é" is 170 bytes as typed and 510 once percent-encoded: past 512 bytes.
    let refused = admin
        .put(
            &format!("/org/{org_id}/ai"),
            &json!({
                "enabled": true,
                "provider": "openai_compatible",
                "baseUrl": format!("{}/{}", fake.url, "é".repeat(85)),
                "model": "gpt-4o",
                "apiKey": OPENAI_ORG_KEY,
            }),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text());
    let intact: OrgAiSettingsView = admin.get(&format!("/org/{org_id}/ai")).await.ok_json();
    assert_eq!(
        intact.base_url.as_deref(),
        Some(format!("{}/org/v1", fake.url).as_str())
    );

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn the_view_and_the_test_use_the_model_a_live_request_uses() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = org_with_stored_compatible_key(&fake).await;
    let admin = &ts.client;

    // Without a key of its own the organization uses the operator's endpoint and model,
    // whatever provider it names; a test of an OpenAI-format model is taken either way.
    let operator = put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "anthropic",
            "model": "",
            "clearApiKey": true,
        }),
    )
    .await;
    assert_eq!(operator.effective_source, AiKeySource::Operator);
    assert_eq!(operator.default_model, "llama-3.3-70b");
    for body in [
        json!({"model": "Qwen/Qwen2.5-72B"}),
        json!({"provider": "anthropic", "model": "Qwen/Qwen2.5-72B"}),
    ] {
        let tried: OrgAiTestResult = admin
            .post(&format!("/org/{org_id}/ai/test"), &body)
            .await
            .ok_json();
        assert_eq!(tried.outcome, AiTestOutcome::Ok, "{body}");
        assert_eq!(tried.source, AiKeySource::Operator, "{body}");
    }

    // With its own Anthropic key, the default shown is Anthropic's, not the operator's.
    let own = put_ai(
        admin,
        &org_id,
        &json!({
            "enabled": true,
            "provider": "anthropic",
            "model": "",
            "apiKey": "sk-ant-org-0123456789abcdef",
        }),
    )
    .await;
    assert_eq!(own.effective_source, AiKeySource::Org);
    assert_eq!(own.default_model, fvoci_model::DEFAULT_AI_MODEL);

    ts.stop().await.expect("stop");
    fake.stop();
}
