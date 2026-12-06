//! API integration tests for ENTERPRISE-gated organization OIDC verified email domains:
//! `can_require_sso` entitlement gating, DNS TXT and verified admin-email ownership proofs,
//! cross-org domain hijacking defense, `/login-options?email=` SSO discovery with full
//! PKCE/state/nonce OIDC login, and SSRF refusal on private issuer URLs.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TestServer};
use crate::fake_oidc::{FakeProvider, Person};
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, grant, on, operator};

fn open_orgs(config: &mut fvoci_server::config::Configuration) {
    with_key_and_private_addresses(config);
    on(config);
    "open".clone_into(&mut config.org_creation);
}

async fn enterprise_server(fake: &FakeProvider) -> (TestServer, String) {
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(open_orgs)
        .start()
        .await
        .init_basic()
        .await;
    ts.app.enable_mock_dns_txt();
    let org_id = org_of(&ts).await;
    (ts, org_id)
}

async fn setup_two_enterprise_orgs(fake: &FakeProvider) -> (TestServer, String, String) {
    let (mut ts, alpha_org) = enterprise_server(fake).await;
    ts.client = operator(&ts, &ts.client).await;
    let beta_ws: Value = ts
        .client2
        .post("/org", &json!({"name": "Beta Corp"}))
        .await
        .created_json();
    let beta_org = beta_ws["orgId"].as_str().expect("beta org id").to_owned();
    for org in [&alpha_org, &beta_org] {
        grant(
            &ts.client,
            org,
            &json!({"tier": "enterprise", "reason": "sso"}),
        )
        .await
        .check_ok();
    }
    (ts, alpha_org, beta_org)
}

#[tokio::test]
async fn verified_domains_enforce_enterprise_entitlement_gate() {
    let fake = FakeProvider::start().await;
    let (mut ts, org_id) = enterprise_server(&fake).await;
    ts.client = operator(&ts, &ts.client).await;
    let path = format!("/org/{org_id}/oidc/domains");

    let refused = ts
        .client
        .post(&path, &json!({"domain": "acme.example"}))
        .await;
    check_plan_limit(&refused, "can_require_sso");

    grant(
        &ts.client,
        &org_id,
        &json!({"tier": "enterprise", "reason": "sso contract"}),
    )
    .await
    .check_ok();
    let claimed: Value = ts
        .client
        .post(&path, &json!({"domain": "Acme.Example."}))
        .await
        .created_json();
    let domain_id = claimed["id"].as_str().expect("domain id").to_owned();
    let token = claimed["verificationToken"]
        .as_str()
        .expect("verification token")
        .to_owned();
    assert_eq!(
        claimed["domain"],
        json!("acme.example"),
        "domain normalized"
    );
    assert_eq!(
        claimed["txtRecordName"],
        json!("_fvoci-sso.acme.example"),
        "prefixed DNS TXT name"
    );
    assert_eq!(claimed["verifiedAt"], Value::Null, "pending until verified");

    grant(
        &ts.client,
        &org_id,
        &json!({"tier": "free", "reason": "downgraded"}),
    )
    .await
    .check_ok();
    ts.app
        .set_dns_txt_records("_fvoci-sso.acme.example", vec![token]);
    let verify_refused = ts
        .client
        .post(
            &format!("{path}/{domain_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await;
    check_plan_limit(&verify_refused, "can_require_sso");

    let listed: Vec<Value> = ts.client.get(&path).await.ok_json();
    assert_eq!(
        listed.len(),
        1,
        "existing claim remains visible on downgrade"
    );
    ts.client
        .delete(&format!("{path}/{domain_id}"))
        .await
        .check_no_content();
    ts.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn dns_txt_verification_drives_oidc_discovery_and_prevents_hijacking() {
    let fake = FakeProvider::start().await;
    let (ts, alpha_org, beta_org) = setup_two_enterprise_orgs(&fake).await;
    set_provider(&ts, &alpha_org, &fake).await;

    let alpha_path = format!("/org/{alpha_org}/oidc/domains");
    let beta_path = format!("/org/{beta_org}/oidc/domains");
    let claimed: Value = ts
        .client
        .post(&alpha_path, &json!({"domain": "acme.example"}))
        .await
        .created_json();
    let claim_id = claimed["id"].as_str().expect("claim id").to_owned();
    let token = claimed["verificationToken"]
        .as_str()
        .expect("token")
        .to_owned();

    let unverified: Value = ts
        .client
        .get("/login-options?email=alice@acme.example")
        .await
        .ok_json();
    assert_eq!(
        unverified["organization"],
        Value::Null,
        "unverified domain must not resolve login"
    );

    let missing_txt = ts
        .client
        .post(
            &format!("{alpha_path}/{claim_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await;
    assert_eq!(
        missing_txt.status,
        StatusCode::CONFLICT,
        "missing TXT rejected"
    );
    assert_eq!(
        missing_txt.value()["reason"],
        json!("domain_verification_failed"),
        "missing TXT reason"
    );

    ts.app
        .set_dns_txt_records("_fvoci-sso.acme.example", vec![token]);
    let verified: Value = ts
        .client
        .post(
            &format!("{alpha_path}/{claim_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await
        .ok_json();
    assert!(
        verified["verifiedAt"].is_i64(),
        "verified timestamp recorded"
    );

    let discovered: Value = ts
        .client
        .get("/login-options?email=Alice@ACME.EXAMPLE")
        .await
        .ok_json();
    assert_eq!(
        discovered["organization"]["id"],
        json!(alpha_org),
        "verified domain resolves to alpha org"
    );
    assert_eq!(
        discovered["organization"]["oidc"],
        json!(true),
        "OIDC flag enabled"
    );

    fake.sign_in_as(Person::new("sub-alice", "alice@acme.example"));
    let resolved_org = discovered["organization"]["id"]
        .as_str()
        .expect("resolved org id");
    let outcome = Browser::new(&ts, &fake).sign_in(resolved_org).await;
    assert!(
        matches!(outcome, Outcome::SignedIn(_)),
        "expected PKCE/state/nonce OIDC sign-in, got {outcome:?}"
    );

    let hijack = ts
        .client2
        .post(&beta_path, &json!({"domain": "acme.example"}))
        .await;
    assert_eq!(hijack.status, StatusCode::CONFLICT, "hijack refused");
    assert_eq!(
        hijack.value()["reason"],
        json!("domain_claimed"),
        "hijack reason"
    );
    ts.client2
        .delete(&format!("{beta_path}/{claim_id}"))
        .await
        .check_not_found();

    ts.teardown().await;
    fake.stop();
}

async fn expect_admin_email_verify_conflict(
    client: &Client,
    base_path: &str,
    domain_id: &str,
    expected_reason: &str,
    label: &str,
) {
    let resp = client
        .post(
            &format!("{base_path}/{domain_id}/verify"),
            &json!({"method": "admin_email"}),
        )
        .await;
    assert_eq!(resp.status, StatusCode::CONFLICT, "{label} status");
    assert_eq!(
        resp.value()["reason"],
        json!(expected_reason),
        "{label} reason"
    );
}

#[tokio::test]
async fn admin_email_verification_blocks_consumer_unverified_and_raced_domains() {
    let fake = FakeProvider::start().await;
    let (ts, alpha_org, beta_org) = setup_two_enterprise_orgs(&fake).await;
    let alpha_path = format!("/org/{alpha_org}/oidc/domains");
    let beta_path = format!("/org/{beta_org}/oidc/domains");

    let consumer: Value = ts
        .client
        .post(&alpha_path, &json!({"domain": "gmail.com"}))
        .await
        .created_json();
    let consumer_id = consumer["id"].as_str().expect("consumer id");
    expect_admin_email_verify_conflict(
        &ts.client,
        &alpha_path,
        consumer_id,
        "domain_verification_failed",
        "consumer domain",
    )
    .await;

    let first_claim: Value = ts
        .client
        .post(&alpha_path, &json!({"domain": "corp.example"}))
        .await
        .created_json();
    let first_id = first_claim["id"].as_str().expect("first id");
    let rival_claim: Value = ts
        .client2
        .post(&beta_path, &json!({"domain": "corp.example"}))
        .await
        .created_json();
    let rival_id = rival_claim["id"].as_str().expect("rival id");

    let alpha_admin = ts.client.me().await.id;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email = 'boss@corp.example', email_verified_at = NULL \
             WHERE id = '{alpha_admin}'"
        ))
        .await
        .expect("set unverified corp email");
    expect_admin_email_verify_conflict(
        &ts.client,
        &alpha_path,
        first_id,
        "domain_verification_failed",
        "unverified admin email",
    )
    .await;

    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email_verified_at = now() WHERE id = '{alpha_admin}'"
        ))
        .await
        .expect("verify alpha admin email");
    let verified: Value = ts
        .client
        .post(
            &format!("{alpha_path}/{first_id}/verify"),
            &json!({"method": "admin_email"}),
        )
        .await
        .ok_json();
    assert!(
        verified["verifiedAt"].is_i64(),
        "admin email verification succeeds"
    );

    let beta_admin = ts.client2.me().await.id;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email = 'other@corp.example', email_verified_at = now() \
             WHERE id = '{beta_admin}'"
        ))
        .await
        .expect("verify beta admin email");
    expect_admin_email_verify_conflict(
        &ts.client2,
        &beta_path,
        rival_id,
        "domain_claimed",
        "raced domain",
    )
    .await;

    ts.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn oidc_provider_refuses_private_issuer_addresses_under_default_ssrf_guard() {
    let ts = Setup::native()
        .configure(|config| {
            config.secret_key = Some(crate::oidc::secret_key());
            config.oidc_allow_private_addresses = false;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    for issuer in [
        "https://127.0.0.1:8443",
        "https://169.254.169.254",
        "http://public.example.com",
    ] {
        let refused = ts
            .client
            .put(
                &format!("/org/{org_id}/oidc"),
                &json!({
                    "issuer": issuer,
                    "clientId": "client",
                    "clientSecret": "secret",
                    "enabled": true,
                    "autoJoin": true,
                    "ssoRequired": false
                }),
            )
            .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{issuer}");
    }
    ts.teardown().await;
}
