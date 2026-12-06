//! API integration tests for ENTERPRISE-gated organization OIDC verified email domains:
//! `can_require_sso` entitlement gating, DNS TXT-only ownership proof (including IDNA and
//! concurrent race handling), cross-org domain hijacking defense, audited operator release
//! via the Unix administration socket, `/login-options?email=` SSO discovery with full
//! PKCE/state/nonce OIDC login, and SSRF refusal on private issuer URLs.

use std::path::PathBuf;

use fvoci_model::new_id;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::admin::socket::{socket_path, socket_request};
use crate::common::{Client, Setup, TestServer};
use crate::fake_oidc::{FakeProvider, Person};
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, grant, on, operator};

fn open_orgs(config: &mut fvoci_server::config::Configuration) {
    with_key_and_private_addresses(config);
    on(config);
    "open".clone_into(&mut config.org_creation);
}

async fn enterprise_server(fake: &FakeProvider, socket: Option<&PathBuf>) -> (TestServer, String) {
    let mut setup = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(open_orgs);
    if let Some(path) = socket {
        setup = setup.admin_socket(path);
    }
    let ts = setup.start().await.init_basic().await;
    ts.app.enable_mock_dns_txt();
    let org_id = org_of(&ts).await;
    (ts, org_id)
}

async fn setup_two_enterprise_orgs(
    fake: &FakeProvider,
    socket: Option<&PathBuf>,
) -> (TestServer, String, String) {
    let (mut ts, alpha_org) = enterprise_server(fake, socket).await;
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

async fn claim_and_verify_dns_txt(
    ts: &TestServer,
    client: &Client,
    org_id: &str,
    domain: &str,
) -> Value {
    let path = format!("/org/{org_id}/oidc/domains");
    let claim: Value = client
        .post(&path, &json!({"domain": domain}))
        .await
        .created_json();
    let claim_id = claim["id"].as_str().expect("claim id");
    let record_name = claim["txtRecordName"].as_str().expect("txt record name");
    let token = claim["verificationToken"]
        .as_str()
        .expect("token")
        .to_owned();
    ts.app.set_dns_txt_records(record_name, vec![token]);
    client
        .post(
            &format!("{path}/{claim_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await
        .ok_json()
}

#[tokio::test]
async fn verified_domains_enforce_enterprise_entitlement_gate() {
    let fake = FakeProvider::start().await;
    let (mut ts, org_id) = enterprise_server(&fake, None).await;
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
    assert_eq!(claimed["domain"], json!("acme.example"));
    assert_eq!(claimed["txtRecordName"], json!("_fvoci-sso.acme.example"));
    assert_eq!(claimed["verifiedAt"], Value::Null);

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
    let (ts, alpha_org, beta_org) = setup_two_enterprise_orgs(&fake, None).await;
    set_provider(&ts, &alpha_org, &fake).await;
    let alpha_path = format!("/org/{alpha_org}/oidc/domains");
    let beta_path = format!("/org/{beta_org}/oidc/domains");

    let claimed: Value = ts
        .client
        .post(&alpha_path, &json!({"domain": "Bücher.Example"}))
        .await
        .created_json();
    let claim_id = claimed["id"].as_str().expect("claim id").to_owned();
    let token = claimed["verificationToken"]
        .as_str()
        .expect("token")
        .to_owned();
    assert_eq!(claimed["domain"], json!("xn--bcher-kva.example"));
    assert_eq!(
        claimed["txtRecordName"],
        json!("_fvoci-sso.xn--bcher-kva.example")
    );

    let unverified: Value = ts
        .client
        .get("/login-options?email=alice@xn--bcher-kva.example")
        .await
        .ok_json();
    assert_eq!(unverified["organization"], Value::Null);

    let missing_txt = ts
        .client
        .post(
            &format!("{alpha_path}/{claim_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await;
    assert_eq!(missing_txt.status, StatusCode::CONFLICT);
    assert_eq!(
        missing_txt.value()["reason"],
        json!("domain_verification_failed")
    );

    ts.app
        .set_dns_txt_records("_fvoci-sso.xn--bcher-kva.example", vec![token]);
    let verified: Value = ts
        .client
        .post(
            &format!("{alpha_path}/{claim_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await
        .ok_json();
    assert!(verified["verifiedAt"].is_i64());

    let discovered: Value = ts
        .client
        .get("/login-options?email=Alice%40B%C3%BCcher.Example")
        .await
        .ok_json();
    assert_eq!(discovered["organization"]["id"], json!(alpha_org));
    assert_eq!(discovered["organization"]["oidc"], json!(true));

    fake.sign_in_as(Person::new("sub-alice", "alice@xn--bcher-kva.example"));
    let outcome = Browser::new(&ts, &fake).sign_in(&alpha_org).await;
    assert!(matches!(outcome, Outcome::SignedIn(_)), "{outcome:?}");

    let hijack = ts
        .client2
        .post(&beta_path, &json!({"domain": "bücher.example"}))
        .await;
    assert_eq!(hijack.status, StatusCode::CONFLICT);
    assert_eq!(hijack.value()["reason"], json!("domain_claimed"));
    ts.client2
        .delete(&format!("{beta_path}/{claim_id}"))
        .await
        .check_not_found();
    ts.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn only_dns_txt_verifies_domains_and_concurrent_verification_has_one_winner() {
    let fake = FakeProvider::start().await;
    let (ts, alpha_org, beta_org) = setup_two_enterprise_orgs(&fake, None).await;
    let alpha_path = format!("/org/{alpha_org}/oidc/domains");
    let beta_path = format!("/org/{beta_org}/oidc/domains");

    let alpha_admin = ts.client.me().await.id;
    for (email, domain) in [
        ("user@gmx.de", "gmx.de"),
        ("boss@corp.example", "corp.example"),
    ] {
        ts.app
            .store()
            .system()
            .execute_unchecked(&format!(
                "UPDATE users SET email = '{email}', email_verified_at = now() \
                 WHERE id = '{alpha_admin}'"
            ))
            .await
            .expect("set verified mailbox");
        let claimed: Value = ts
            .client
            .post(&alpha_path, &json!({"domain": domain}))
            .await
            .created_json();
        let claim_id = claimed["id"].as_str().expect("claim id");
        let legacy = ts
            .client
            .post(
                &format!("{alpha_path}/{claim_id}/verify"),
                &json!({"method": "admin_email"}),
            )
            .await;
        assert_eq!(legacy.status, StatusCode::BAD_REQUEST, "{domain}");
        let no_txt = ts
            .client
            .post(
                &format!("{alpha_path}/{claim_id}/verify"),
                &json!({"method": "dns_txt"}),
            )
            .await;
        assert_eq!(no_txt.status, StatusCode::CONFLICT, "{domain}");
        assert_eq!(
            no_txt.value()["reason"],
            json!("domain_verification_failed")
        );
    }

    let alpha_race: Value = ts
        .client
        .post(&alpha_path, &json!({"domain": "raced.example"}))
        .await
        .created_json();
    let beta_race: Value = ts
        .client2
        .post(&beta_path, &json!({"domain": "raced.example"}))
        .await
        .created_json();
    ts.app.set_dns_txt_records(
        "_fvoci-sso.raced.example",
        vec![
            alpha_race["verificationToken"]
                .as_str()
                .expect("a token")
                .to_owned(),
            beta_race["verificationToken"]
                .as_str()
                .expect("b token")
                .to_owned(),
        ],
    );
    let alpha_verify_path = format!(
        "{alpha_path}/{}/verify",
        alpha_race["id"].as_str().expect("a id")
    );
    let beta_verify_path = format!(
        "{beta_path}/{}/verify",
        beta_race["id"].as_str().expect("b id")
    );
    let dns_body = json!({"method": "dns_txt"});
    let (res_a, res_b) = tokio::join!(
        ts.client.post(&alpha_verify_path, &dns_body),
        ts.client2.post(&beta_verify_path, &dns_body),
    );
    let mut statuses = [res_a.status.as_u16(), res_b.status.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    let loser = if res_a.status == StatusCode::CONFLICT {
        res_a
    } else {
        res_b
    };
    assert_eq!(loser.value()["reason"], json!("domain_claimed"));
    ts.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn operator_release_frees_verified_domain_for_legitimate_owner() {
    let fake = FakeProvider::start().await;
    let socket = socket_path();
    let (ts, alpha_org, beta_org) = setup_two_enterprise_orgs(&fake, Some(&socket)).await;
    set_provider(&ts, &alpha_org, &fake).await;
    ts.client2
        .put(
            &format!("/org/{beta_org}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": "beta-client",
                "clientSecret": "beta-secret",
                "autoJoin": true,
            }),
        )
        .await
        .check_ok();

    let alpha_verified =
        claim_and_verify_dns_txt(&ts, &ts.client, &alpha_org, "corp.example").await;
    let alpha_claim_id = alpha_verified["id"].as_str().expect("alpha claim id");
    let before: Value = ts
        .client
        .get("/login-options?email=ceo@corp.example")
        .await
        .ok_json();
    assert_eq!(before["organization"]["id"], json!(alpha_org));

    // Operator release route is never exposed on TCP and refuses mismatched org/claim.
    let tcp_refused = ts
        .client
        .post_empty(&format!(
            "/admin/orgs/{alpha_org}/sso/domains/{alpha_claim_id}/release"
        ))
        .await;
    tcp_refused.check_not_found();
    assert_eq!(tcp_refused.error_message(), "route not found");
    for path in [
        format!("/api/v1/admin/orgs/{beta_org}/sso/domains/{alpha_claim_id}/release"),
        format!(
            "/api/v1/admin/orgs/{alpha_org}/sso/domains/{}/release",
            new_id()
        ),
    ] {
        socket_request(&socket, "POST", &path, "")
            .await
            .check_error(404, "not-found", "verified domain not found");
    }

    socket_request(
        &socket,
        "POST",
        &format!("/api/v1/admin/orgs/{alpha_org}/sso/domains/{alpha_claim_id}/release"),
        "",
    )
    .await
    .check_no_content();
    let audit_rows = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT action FROM operator_audit_log \
             WHERE action = 'release_sso_domain' AND outcome = 'succeeded' \
               AND target_org_id = '{alpha_org}'"
        ))
        .await
        .expect("operator audit query");
    assert_eq!(audit_rows, vec!["release_sso_domain"]);

    let alpha_remaining: Vec<Value> = ts
        .client
        .get(&format!("/org/{alpha_org}/oidc/domains"))
        .await
        .ok_json();
    assert_eq!(
        alpha_remaining,
        Vec::<Value>::new(),
        "org A no longer holds corp.example"
    );
    let after_release: Value = ts
        .client
        .get("/login-options?email=ceo@corp.example")
        .await
        .ok_json();
    assert_eq!(after_release["organization"], Value::Null);

    let beta_verified = claim_and_verify_dns_txt(&ts, &ts.client2, &beta_org, "corp.example").await;
    assert!(beta_verified["verifiedAt"].is_i64());
    let discovered_b: Value = ts
        .client
        .get("/login-options?email=ceo@corp.example")
        .await
        .ok_json();
    assert_eq!(discovered_b["organization"]["id"], json!(beta_org));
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
