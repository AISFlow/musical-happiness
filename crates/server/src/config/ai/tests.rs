use super::*;
use serde_json::{Map, Value};

fn settings(url: &str) -> AiSettings {
    AiSettings {
        anthropic_api_url: url.to_owned(),
        ..AiSettings::default()
    }
}

#[test]
fn a_server_waits_as_long_as_an_answer_takes_and_a_minute_of_silence() {
    let service = AiSettings::default().service().expect("checked");
    assert_eq!(
        (
            service.timeout,
            service.idle_timeout,
            service.keep_alive,
            service.connect_timeout
        ),
        (
            Duration::from_mins(10),
            Duration::from_mins(1),
            Duration::from_secs(15),
            Duration::from_secs(10)
        )
    );
    let short = AiSettings {
        timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_millis(300),
        ..AiSettings::default()
    }
    .service()
    .expect("checked");
    assert_eq!(
        (short.idle_timeout, short.keep_alive),
        (Duration::from_millis(300), Duration::from_millis(100))
    );
    let tiny = AiSettings {
        idle_timeout: Duration::ZERO,
        ..AiSettings::default()
    }
    .service()
    .expect("checked");
    assert_eq!(tiny.keep_alive, Duration::from_millis(1));
    let shorter = AiSettings {
        timeout: Duration::from_millis(300),
        ..AiSettings::default()
    }
    .service()
    .expect("checked");
    assert_eq!(
        shorter.idle_timeout,
        Duration::from_millis(300),
        "never past the whole"
    );
}

#[test]
fn by_default_the_assistant_has_no_key_of_the_operator_and_the_default_model() {
    let service = AiSettings::default().service().expect("checked");
    assert_eq!(service.anthropic_url, "https://api.anthropic.com");
    assert_eq!(service.operator_provider(), AiProvider::Anthropic);
    assert_eq!(service.operator_key(), None);
    assert_eq!(service.default_model(), DEFAULT_AI_MODEL);
    assert_eq!(service.per_user_hour, Some(30));
    assert_eq!(service.per_org_hour, Some(200));
    assert_eq!(service.org_addresses, Addresses::PublicOnly);
    let unlimited = AiSettings {
        ai_requests_per_user_hour: 0,
        ai_requests_per_org_hour: 0,
        ..AiSettings::default()
    };
    let service = unlimited.service().expect("checked");
    assert_eq!((service.per_user_hour, service.per_org_hour), (None, None));
}

#[test]
fn the_address_is_https_or_plain_to_this_machine_and_names_a_host_only() {
    let url = |value: &str| {
        settings(value)
            .service()
            .map(|service| service.anthropic_url)
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        url("https://api.anthropic.com/"),
        Ok("https://api.anthropic.com".to_owned())
    );
    assert_eq!(
        url("http://127.0.0.1:18599"),
        Ok("http://127.0.0.1:18599".to_owned())
    );
    assert_eq!(url("http://[::1]:9"), Ok("http://[::1]:9".to_owned()));
    for refused in [
        "http://api.anthropic.com",
        "http://localhost:8080",
        "https://user:secret-pass@api.anthropic.com",
        "https://api.anthropic.com/v1",
        "https://api.anthropic.com/?beta",
        "https://opencode.ai",
        "ftp://127.0.0.1",
        "api.anthropic.com",
    ] {
        let error = url(refused).expect_err(refused);
        assert!(error.contains("anthropic_api_url"), "{error}");
        assert!(!error.contains("secret-pass"), "{error}");
    }
}

#[test]
fn operator_openai_compatible_accepts_private_urls_and_refuses_opencode() {
    for allowed_url in [
        "http://127.0.0.1:8080/v1/",
        "http://10.0.0.5:8000/v1",
        "http://vllm:8000/v1",
        "https://llm.internal.example/openai/v1",
    ] {
        let svc = AiSettings {
            ai_provider: "openai_compatible".to_owned(),
            ai_api_url: allowed_url.to_owned(),
            ai_api_key: "sk-operator-local-key".to_owned(),
            ai_default_model: "Qwen/Qwen2.5-72B-Instruct".to_owned(),
            ..AiSettings::default()
        }
        .service()
        .unwrap_or_else(|e| panic!("{allowed_url}: {e}"));
        assert_eq!(svc.operator_provider(), AiProvider::OpenaiCompatible);
        assert_eq!(svc.default_model(), "Qwen/Qwen2.5-72B-Instruct");
        assert_eq!(
            svc.operator_key().map(ApiKey::expose),
            Some("sk-operator-local-key")
        );
    }

    // Refuses opencode.ai and any subdomain as the server's default provider.
    for opencode_url in [
        "https://opencode.ai/inference/openai/v1",
        "https://OPENCODE.AI/inference/go/openai/v1",
        "https://api.opencode.ai/v1",
        "https://opencode.ai./v1",
    ] {
        let error = AiSettings {
            ai_provider: "openai_compatible".to_owned(),
            ai_api_url: opencode_url.to_owned(),
            ai_api_key: "sk-opencode-key".to_owned(),
            ai_default_model: "gpt-5".to_owned(),
            ..AiSettings::default()
        }
        .service()
        .expect_err(opencode_url)
        .to_string();
        assert!(
            error.contains("opencode.ai"),
            "must refuse opencode.ai: {error}"
        );
    }

    // Refuses unknown provider, credentials/query/fragment, missing url or default model.
    for (cfg, expected_key) in [
        (
            AiSettings {
                ai_provider: "opencode".to_owned(),
                ..AiSettings::default()
            },
            "ai_provider",
        ),
        (
            AiSettings {
                ai_provider: "openai_compatible".to_owned(),
                ai_api_key: "sk-key".to_owned(),
                ai_default_model: "gpt-4o".to_owned(),
                ..AiSettings::default()
            },
            "ai_api_url",
        ),
        (
            AiSettings {
                ai_provider: "openai_compatible".to_owned(),
                ai_api_url: "http://127.0.0.1:8080/v1".to_owned(),
                ai_api_key: "sk-key".to_owned(),
                ..AiSettings::default()
            },
            "ai_default_model",
        ),
        (
            AiSettings {
                ai_provider: "openai_compatible".to_owned(),
                ai_api_url: "https://user:topsecret@example.com/v1".to_owned(),
                ai_api_key: "sk-key".to_owned(),
                ai_default_model: "gpt-4o".to_owned(),
                ..AiSettings::default()
            },
            "ai_api_url",
        ),
        (
            AiSettings {
                ai_provider: "openai_compatible".to_owned(),
                ai_api_url: "https://example.com/v1#frag".to_owned(),
                ai_api_key: "sk-key".to_owned(),
                ai_default_model: "gpt-4o".to_owned(),
                ..AiSettings::default()
            },
            "ai_api_url",
        ),
    ] {
        let error = cfg.service().expect_err(expected_key).to_string();
        assert!(error.contains(expected_key), "{error}");
        assert!(!error.contains("topsecret"), "{error}");
    }
}

#[test]
fn the_operators_key_is_text_a_header_carries_and_is_never_said() {
    let with = |key: &str| AiSettings {
        anthropic_api_key: key.to_owned(),
        ..AiSettings::default()
    };
    let service = with("  sk-ant-secret-value  ").service().expect("taken");
    assert_eq!(
        service.operator_key().map(ApiKey::expose),
        Some("sk-ant-secret-value"),
        "without the blanks around it"
    );
    for refused in ["sk-ant secret", "sk-ant-secret\nX-Other: 1", "sk-ant-비밀"] {
        let error = with(refused).service().expect_err(refused).to_string();
        assert!(error.contains("anthropic_api_key"), "{error}");
        assert!(!error.contains("sk-ant"), "{error}");
    }
    let shown = format!("{:?} {service:?}", with("sk-ant-secret-value"));
    assert!(!shown.contains("sk-ant-secret-value"), "{shown}");
    assert!(shown.contains("has_anthropic_api_key: true"), "{shown}");

    let openai_cfg = AiSettings {
        ai_provider: "openai_compatible".to_owned(),
        ai_api_url: "http://127.0.0.1:8080/v1".to_owned(),
        ai_api_key: "sk-openai-operator-secret".to_owned(),
        ai_default_model: "gpt-4o".to_owned(),
        ..AiSettings::default()
    };
    let openai_svc = openai_cfg.service().expect("checked");
    let shown = format!("{openai_cfg:?} {openai_svc:?}");
    assert!(!shown.contains("sk-openai-operator-secret"), "{shown}");
    assert!(shown.contains("has_ai_api_key: true"), "{shown}");
}

#[test]
fn the_default_model_is_a_models_name() {
    let with = |model: &str| AiSettings {
        anthropic_default_model: model.to_owned(),
        ..AiSettings::default()
    };
    assert_eq!(
        with("claude-sonnet-5-5")
            .service()
            .expect("taken")
            .default_model(),
        "claude-sonnet-5-5"
    );
    for refused in ["Claude", "claude opus", "claude/../x", "-claude"] {
        let error = with(refused).service().expect_err(refused);
        assert!(
            error.to_string().contains("anthropic_default_model"),
            "{error}"
        );
    }
}

#[test]
fn opencode_api_url_defaults_and_accepts_https_or_loopback_http() {
    let default_svc = AiSettings::default().service().expect("default");
    assert_eq!(default_svc.opencode_url, "https://opencode.ai");
    assert_eq!(default_svc.opencode_addresses, Addresses::PublicOnly);

    let local_svc = AiSettings {
        opencode_api_url: "http://127.0.0.1:27050/".to_owned(),
        ..AiSettings::default()
    }
    .service()
    .expect("loopback http");
    assert_eq!(local_svc.opencode_url, "http://127.0.0.1:27050");
    assert_eq!(local_svc.opencode_addresses, Addresses::Any);

    for bad in [
        "http://opencode.ai",
        "https://opencode.ai/inference",
        "https://user:pass@opencode.ai",
    ] {
        let err = AiSettings {
            opencode_api_url: bad.to_owned(),
            ..AiSettings::default()
        }
        .service()
        .expect_err(bad)
        .to_string();
        assert!(err.contains("opencode_api_url"), "{err}");
    }
}

#[test]
fn a_secret_of_another_type_is_refused_without_its_value() {
    for secret_key in ["anthropic_api_key", "ai_api_key"] {
        let mut keys = Map::new();
        keys.insert(secret_key.to_owned(), Value::from(12_345_678));
        let error = outbound::check_secrets_are_text(&keys, &SECRET_KEYS).expect_err("a number");
        assert_eq!(error.to_string(), format!("{secret_key} must be a string"));
    }
}
