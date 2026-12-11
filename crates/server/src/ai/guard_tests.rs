//! Public-address guard tests for organization-supplied `openai_compatible` URLs:
//! every non-public IP range, non-HTTPS/credentials/fragment/opencode.ai refusals,
//! and DNS hostnames resolving to private addresses.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fvoci_model::AiTestOutcome;
use tokio::net::TcpListener;

use super::client_tests::{test_key, test_prompt};
use super::openai::{OpenAiCompatible, UrlRefusal};
use super::stream::{Endpoint, Failure, TokenLimitField};
use crate::egress::{Addresses, CheckedResolver};

fn public_client_with(resolver: CheckedResolver) -> OpenAiCompatible {
    OpenAiCompatible::with_resolver(
        resolver,
        Addresses::PublicOnly,
        Duration::from_secs(5),
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .expect("client")
}

#[tokio::test]
async fn public_address_guard_refuses_non_https_credentials_opencode_and_private_ranges() {
    let client = public_client_with(CheckedResolver::new(Addresses::PublicOnly));

    assert_eq!(
        client.check_org_base_url("http://api.example.com/v1").await,
        Err(UrlRefusal::NotHttps)
    );
    assert_eq!(
        client
            .check_org_base_url("https://user:pass@api.example.com/v1")
            .await,
        Err(UrlRefusal::Credentials)
    );
    assert_eq!(
        client
            .check_org_base_url("https://api.example.com/v1#frag")
            .await,
        Err(UrlRefusal::InvalidUrl)
    );
    assert_eq!(
        client
            .check_org_base_url("https://api.example.com/v1?a=1")
            .await,
        Err(UrlRefusal::InvalidUrl)
    );
    for opencode in [
        "https://opencode.ai/inference/openai/v1",
        "https://sub.opencode.ai/v1",
    ] {
        assert_eq!(
            client.check_org_base_url(opencode).await,
            Err(UrlRefusal::OpencodeHost),
            "{opencode}"
        );
    }

    for private_literal in [
        "https://127.0.0.1/v1",
        "https://127.0.0.1:8080/v1",
        "https://10.0.0.1/v1",
        "https://172.16.0.1/v1",
        "https://192.168.1.1/v1",
        "https://169.254.169.254/v1",
        "https://100.64.0.1/v1",
        "https://224.0.0.1/v1",
        "https://[::1]/v1",
        "https://[fc00::1]/v1",
        "https://[fd12:3456::1]/v1",
        "https://[fe80::1]/v1",
        "https://[ff02::1]/v1",
        "https://[::ffff:127.0.0.1]/v1",
        "https://[::ffff:10.0.0.1]/v1",
        "https://[::ffff:169.254.169.254]/v1",
    ] {
        assert_eq!(
            client.check_org_base_url(private_literal).await,
            Err(UrlRefusal::NotPublic),
            "{private_literal}"
        );
    }
}

#[tokio::test]
async fn public_address_guard_refuses_dns_names_resolving_to_private_addresses() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let accepted_ref = Arc::clone(&accepted);
    let accept_task = tokio::spawn(async move {
        while listener.accept().await.is_ok() {
            accepted_ref.fetch_add(1, Ordering::SeqCst);
        }
    });
    let lookups = Arc::new(AtomicUsize::new(0));
    let lookups_ref = Arc::clone(&lookups);
    let guarded = public_client_with(CheckedResolver::answering(
        Addresses::PublicOnly,
        move |_| {
            lookups_ref.fetch_add(1, Ordering::SeqCst);
            vec!["127.0.0.1".parse::<IpAddr>().expect("ip")]
        },
    ));

    let url = format!("https://sneaky.example.test:{port}/v1");
    assert_eq!(
        guarded.check_org_base_url(&url).await,
        Err(UrlRefusal::NotPublic)
    );
    let endpoint = Endpoint {
        base_url: url,
        addresses: Addresses::PublicOnly,
        token_limit: TokenLimitField::MaxTokens,
        opencode_session: None,
    };
    let before_requests = lookups.load(Ordering::SeqCst);
    assert_eq!(
        guarded
            .ask(&endpoint, &test_key(), "gpt-4o", &test_prompt(), 64)
            .await
            .expect_err("connect-time DNS check refuses loopback"),
        Failure::Unreachable
    );
    assert_eq!(
        guarded.check(&endpoint, &test_key(), "gpt-4o").await,
        AiTestOutcome::Unreachable
    );
    assert!(
        lookups.load(Ordering::SeqCst) >= before_requests + 2,
        "connect-time DNS resolver must be invoked for both ask and check"
    );
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        0,
        "no TCP connection may reach the loopback listener"
    );
    accept_task.abort();

    let mixed = public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
        vec![
            "93.184.216.34".parse::<IpAddr>().expect("public"),
            "10.0.0.5".parse::<IpAddr>().expect("private"),
        ]
    }));
    assert_eq!(
        mixed
            .check_org_base_url("https://mixed.example.test/v1")
            .await,
        Err(UrlRefusal::NotPublic)
    );

    let public_client =
        public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
            vec!["93.184.216.34".parse::<IpAddr>().expect("public")]
        }));
    assert_eq!(
        public_client
            .check_org_base_url("https://llm.example.test/v1/")
            .await,
        Ok("https://llm.example.test/v1".to_owned())
    );
}

#[tokio::test]
async fn normalized_base_url_enforces_byte_limit_after_percent_encoding() {
    let client = public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
        vec!["93.184.216.34".parse::<IpAddr>().expect("public")]
    }));
    // "https://api.example.com/" (24 bytes) + 81 * "%C3%A9" (486 bytes) = 510 bytes <= 512.
    let fits = format!("https://api.example.com/{}", "é".repeat(81));
    assert!(fits.len() < 512);
    let normalized = client
        .check_org_base_url(&fits)
        .await
        .expect("510-byte normalized URL fits");
    assert_eq!(normalized.len(), 510);

    // 82 * "%C3%A9" (492 bytes) + 24 bytes = 516 bytes > 512: must be refused before save.
    let overflows = format!("https://api.example.com/{}", "é".repeat(82));
    assert!(overflows.len() < 512);
    assert_eq!(
        client.check_org_base_url(&overflows).await,
        Err(UrlRefusal::InvalidUrl)
    );
}
