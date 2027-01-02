//! Where the text of an organization goes by its plan, and which endpoints are refused.

use std::time::Duration;

use fvoci_store::embeddings::OrgEmbeddings;

use super::*;
use crate::config::search::PlatformLane;

const FREE: Entitlements = Entitlements {
    can_use_byok_embeddings: false,
    can_use_hosted_embeddings: false,
    can_enforce_private_embeddings: false,
    ..Entitlements::UNLIMITED
};
const EDU: Entitlements = Entitlements {
    can_use_byok_embeddings: true,
    ..FREE
};
const PAID: Entitlements = Entitlements {
    can_use_hosted_embeddings: true,
    ..EDU
};
const ENTERPRISE: Entitlements = Entitlements {
    can_enforce_private_embeddings: true,
    ..PAID
};

/// The platform's service, at `url` for both lanes; none without one.
fn service(url: Option<&str>) -> EmbedService {
    let lane = url.map(|url| PlatformLane {
        url: url.to_owned(),
        timeout: Duration::from_secs(1),
    });
    EmbedService {
        query: lane.clone(),
        index: lane,
        query_timeout: Duration::from_secs(1),
        key: None,
        model: crate::config::search::DEFAULT_EMBED_MODEL
            .parse()
            .expect("a model"),
    }
}

fn settings(provider: Provider, endpoint: Option<&str>) -> EmbeddingOrg {
    EmbeddingOrg {
        org_id: "org".to_owned(),
        shared: true,
        settings: OrgEmbeddings {
            provider,
            endpoint: endpoint.map(str::to_owned),
            ..OrgEmbeddings::default()
        },
    }
}

fn key() -> Option<EmbedKey> {
    EmbedKey::new("sk-test-0000")
}

#[test]
fn each_plan_goes_where_its_capabilities_alone_let_it() {
    let (free, edu, paid, enterprise) = (FREE, EDU, PAID, ENTERPRISE);
    let hosted = settings(Provider::Hosted, None);
    let openai = settings(Provider::OpenAi, None);
    let on = service(Some("https://embed.example.com"));
    assert_eq!(
        route(&free, &hosted, &on, None),
        Route::Lexical(Lexical::NotEntitled)
    );
    assert_eq!(
        route(&free, &openai, &on, key()),
        Route::Lexical(Lexical::NotEntitled)
    );
    assert_eq!(
        route(&edu, &hosted, &on, None),
        Route::Lexical(Lexical::NotEntitled),
        "EDU is never hosted"
    );
    assert!(
        matches!(route(&edu, &openai, &on, key()), Route::Tenant { .. }),
        "EDU brings its key"
    );
    assert!(matches!(
        route(&paid, &hosted, &on, None),
        Route::Platform { .. }
    ));
    assert!(
        matches!(route(&paid, &openai, &on, key()), Route::Tenant { .. }),
        "a key of its own wins"
    );
    assert_eq!(
        route(&paid, &openai, &on, None),
        Route::Lexical(Lexical::NoKey),
        "and without it, not the platform's"
    );
    assert_eq!(
        route(&paid, &hosted, &service(None), None),
        Route::Lexical(Lexical::NoService)
    );
    let custom = settings(
        Provider::Custom,
        Some("https://embed.example.com/v1/embeddings"),
    );
    assert_eq!(
        route(&paid, &custom, &on, key()),
        Route::Lexical(Lexical::NotEntitled),
        "an endpoint of its own is ENTERPRISE's"
    );
    assert!(matches!(
        route(&enterprise, &custom, &on, None),
        Route::Tenant { key: None, .. }
    ));
    let mut private = settings(Provider::Hosted, None);
    private.settings.private_only = true;
    assert_eq!(
        route(&enterprise, &private, &on, None),
        Route::Lexical(Lexical::PrivateOnly)
    );
    assert!(
        matches!(route(&paid, &private, &on, None), Route::Platform { .. }),
        "the flag is ENTERPRISE's to set"
    );
    for entitlements in [free, edu, paid, enterprise, Entitlements::UNLIMITED] {
        for chosen in [&hosted, &openai, &custom] {
            let personal = EmbeddingOrg {
                shared: false,
                ..chosen.clone()
            };
            assert_eq!(
                route(&entitlements, &personal, &on, key()),
                Route::Lexical(Lexical::PersonalSpace),
                "a space of a person sends nothing out"
            );
        }
    }
}

#[test]
fn an_endpoint_of_its_own_is_https_to_a_public_name_or_address() {
    let model: ModelName = "m".parse().expect("a model");
    let custom = |url: &str| TenantEndpoint::of(Provider::Custom, &model, Some(url));
    assert!(custom("https://embed.example.com/v1/embeddings").is_ok());
    assert!(custom("https://8.8.8.8/v1/embeddings").is_ok());
    for refused in [
        "https://169.254.169.254/latest/meta-data",
        "https://127.0.0.1/v1/embeddings",
        "https://0x7f000001/v1/embeddings",
        "https://[::1]/v1/embeddings",
        "https://10.0.0.8/v1/embeddings",
        "https://172.16.0.1/v1/embeddings",
        "https://192.168.1.1/v1/embeddings",
        "https://100.64.0.1/v1/embeddings",
        "https://[fe80::1]/v1/embeddings",
        "https://[fd00::1]/v1/embeddings",
        "https://[::ffff:127.0.0.1]/v1/embeddings",
        "https://[::ffff:a9fe:a9fe]/v1/embeddings",
        "https://postgres/v1/embeddings",
        "https://embed-index:8080/v1/embeddings",
        "https://localhost/v1/embeddings",
        "http://embed.example.com/v1/embeddings",
        "https://user:pass@embed.example.com/v1/embeddings",
        "https://embed.example.com/v1/embeddings?next=http://10.0.0.1",
        "file:///etc/passwd",
    ] {
        assert_eq!(custom(refused), Err(Lexical::BadEndpoint), "{refused}");
    }
    assert_eq!(
        custom(&format!(
            "https://embed.example.com/{}",
            "a".repeat(MAX_ENDPOINT_CHARS)
        )),
        Err(Lexical::BadEndpoint)
    );
    // Unicode path shorter than 512 bytes raw, but > 512 bytes once percent-encoded.
    let unicode_expanded = format!("https://embed.example.com/{}", "가".repeat(60));
    assert!(unicode_expanded.len() <= MAX_ENDPOINT_CHARS);
    assert_eq!(custom(&unicode_expanded), Err(Lexical::BadEndpoint));
    let svc = service(Some("https://embed.example.com"));
    let stored_other: ModelName = "old-hosted-model".parse().expect("a model");
    assert_eq!(
        model_of(Provider::Hosted, Some(&stored_other), &svc),
        svc.model,
        "Hosted always uses the platform service model"
    );
    assert_eq!(
        TenantEndpoint::of(Provider::Custom, &model, None),
        Err(Lexical::BadEndpoint)
    );
    assert_eq!(
        TenantEndpoint::of(Provider::Hosted, &model, None),
        Err(Lexical::BadEndpoint)
    );
    let gemini = TenantEndpoint::of(
        Provider::Gemini,
        &"gemini-embedding-001".parse().expect("a model"),
        Some("https://10.0.0.1"),
    )
    .expect("the provider's own address, whatever was given");
    assert_eq!(
        gemini.url().as_str(),
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-embedding-001:batchEmbedContents"
    );
}
