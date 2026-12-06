//! Store tests for verified email-domain claims (`org_verified_domains`) and webhook
//! payload format persistence (`webhook_endpoints.payload_format`).

use fvoci_model::{
    DNS_TXT_TOKEN_PREFIX, EmailDomain, OrgRole, WebhookEventType, WebhookPayloadFormat, new_id,
};
use fvoci_store::{
    ClaimLimits, DomainClaimResult, DomainVerifyResult, EndpointChange, EndpointMade,
    NewEndpointRow, Store, StoredProvider,
};

use crate::common;

/// Claims and verifies a distinct test domain for `store`'s organization (used by
/// `tenancy_tables::something_in_every_table`).
pub(crate) async fn seed_domain(store: &Store, user_id: &str, username: &str) {
    let domain = EmailDomain::parse(&format!("{username}.example.test")).expect("valid domain");
    let token = format!("{DNS_TXT_TOKEN_PREFIX}seed-{username}-1234567890");
    let id = new_id();
    let claimed = store
        .claim_org_domain(&id, &domain, &token, user_id)
        .await
        .expect("claim domain");
    assert!(
        matches!(claimed, DomainClaimResult::Claimed(_)),
        "{claimed:?}"
    );
    let verified = store
        .mark_org_domain_verified(&id, user_id)
        .await
        .expect("verify domain");
    assert!(
        matches!(verified, DomainVerifyResult::Verified(_)),
        "{verified:?}"
    );
}

async fn make_org_admin(org_store: &Store, org_id: &str, user_id: &str) {
    org_store
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_id}', '{user_id}', '{}', now()) \
             ON CONFLICT (org_id, user_id) DO UPDATE SET role = excluded.role",
            OrgRole::Admin.as_str()
        ))
        .await
        .expect("admin role");
}

async fn enable_alpha_oidc(alpha_store: &Store, alpha_id: &str) {
    alpha_store
        .execute_unchecked(&format!(
            "UPDATE organizations SET name = 'Org Alpha' WHERE id = '{alpha_id}'"
        ))
        .await
        .expect("name org alpha");
    alpha_store
        .put_oidc_provider(&StoredProvider {
            id: String::new(),
            org_id: alpha_id.to_owned(),
            issuer: "https://idp.alpha.example".to_owned(),
            client_id: "alpha-client".to_owned(),
            sealed_client_secret: String::new(),
            auto_join: true,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            sso_required: false,
            revision: 0,
        })
        .await
        .expect("provider");
}

async fn claim_domain(store: &Store, id: &str, domain: &EmailDomain, token: &str, admin: &str) {
    let claimed = store
        .claim_org_domain(id, domain, token, admin)
        .await
        .expect("claim domain");
    assert!(
        matches!(claimed, DomainClaimResult::Claimed(_)),
        "{claimed:?}"
    );
}

#[tokio::test]
async fn verified_domain_is_unique_across_organizations_and_resolves_only_when_verified() {
    let test = common::setup().await;
    let alpha_id = test.org_id.clone();
    let (beta_id, _) = common::organization(&test.store, "Org Beta").await;
    let alpha_store = test.store.clone();
    let beta_store = test.store.for_org(&beta_id).expect("org beta");
    let alpha_admin = crate::webhooks::admin(&test, "admin_a").await;
    let beta_admin = common::user(&test, "admin_b").await;
    make_org_admin(&beta_store, &beta_id, &beta_admin).await;
    enable_alpha_oidc(&alpha_store, &alpha_id).await;

    let acme = EmailDomain::parse("acme.example").expect("valid domain");
    let alpha_claim = new_id();
    let beta_claim = new_id();
    claim_domain(
        &alpha_store,
        &alpha_claim,
        &acme,
        "fvoci-sso-verify=aaaaaaaaaaaaaaaa",
        &alpha_admin,
    )
    .await;
    claim_domain(
        &beta_store,
        &beta_claim,
        &acme,
        "fvoci-sso-verify=bbbbbbbbbbbbbbbb",
        &beta_admin,
    )
    .await;
    assert_eq!(
        test.login_organization_by_domain(&acme)
            .await
            .expect("unverified lookup"),
        None
    );

    assert!(matches!(
        alpha_store
            .mark_org_domain_verified(&alpha_claim, &alpha_admin)
            .await
            .expect("verify alpha"),
        DomainVerifyResult::Verified(_)
    ));
    let resolved = test
        .login_organization_by_domain(&acme)
        .await
        .expect("verified lookup")
        .expect("org alpha");
    assert_eq!(
        (resolved.id, resolved.name, resolved.oidc),
        (alpha_id.clone(), "Org Alpha".to_owned(), true)
    );

    assert_eq!(
        beta_store
            .mark_org_domain_verified(&beta_claim, &beta_admin)
            .await
            .expect("verify beta collision"),
        DomainVerifyResult::ClaimedByAnotherOrg
    );
    assert_eq!(
        test.verified_domain_owner(&acme)
            .await
            .expect("owner")
            .as_deref(),
        Some(alpha_id.as_str())
    );
    assert_eq!(
        beta_store
            .org_verified_domain(&alpha_claim)
            .await
            .expect("rls"),
        None
    );
    assert!(
        !beta_store
            .delete_org_verified_domain(&alpha_claim, &beta_admin)
            .await
            .expect("rls delete")
    );

    assert!(
        alpha_store
            .delete_org_verified_domain(&alpha_claim, &alpha_admin)
            .await
            .expect("delete alpha")
    );
    assert!(matches!(
        beta_store
            .mark_org_domain_verified(&beta_claim, &beta_admin)
            .await
            .expect("verify beta after release"),
        DomainVerifyResult::Verified(_)
    ));
    test.teardown().await;
}

#[tokio::test]
async fn operator_release_removes_verified_domain_and_ignores_other_orgs() {
    let test = common::setup().await;
    let alpha_id = test.org_id.clone();
    let (beta_id, _) = common::organization(&test.store, "Org Beta").await;
    let beta_store = test.store.for_org(&beta_id).expect("org beta");
    let beta_admin = common::user(&test, "rel_admin_b").await;
    make_org_admin(&beta_store, &beta_id, &beta_admin).await;

    let domain = EmailDomain::parse("release.example").expect("valid domain");
    let claim_id = new_id();
    assert!(matches!(
        beta_store
            .claim_org_domain(
                &claim_id,
                &domain,
                "fvoci-sso-verify=cccccccccccccccc",
                &beta_admin
            )
            .await
            .expect("claim beta"),
        DomainClaimResult::Claimed(_)
    ));
    assert!(matches!(
        beta_store
            .mark_org_domain_verified(&claim_id, &beta_admin)
            .await
            .expect("verify beta"),
        DomainVerifyResult::Verified(_)
    ));
    assert_eq!(
        test.release_org_verified_domain_as_operator(&alpha_id, &claim_id, None)
            .await
            .expect("wrong org release"),
        None
    );
    assert_eq!(
        test.release_org_verified_domain_as_operator(&beta_id, &claim_id, None)
            .await
            .expect("operator release beta"),
        Some("release.example".to_owned())
    );
    assert_eq!(
        test.verified_domain_owner(&domain)
            .await
            .expect("owner cleared"),
        None
    );
    test.teardown().await;
}

#[tokio::test]
async fn webhook_payload_format_persists_patches_and_flows_to_claimed_deliveries() {
    let test = common::setup().await;
    let admin = crate::webhooks::admin(&test, "fmt_admin").await;
    let id = new_id();
    let made = test
        .create_webhook_endpoint(
            NewEndpointRow {
                id: &id,
                workspace_id: None,
                url: "https://hooks.slack.com/services/T00/B00/XXX",
                description: "Slack alerts",
                events: &[WebhookEventType::CardCreated],
                payload_format: WebhookPayloadFormat::Slack,
                secret_sealed: "sealed",
            },
            &admin,
        )
        .await
        .expect("create slack endpoint");
    let EndpointMade::Made(endpoint) = made else {
        panic!("expected Made, got {made:?}");
    };
    assert_eq!(endpoint.payload_format, WebhookPayloadFormat::Slack);

    let patched = test
        .change_webhook_endpoint(
            &id,
            EndpointChange {
                payload_format: Some(WebhookPayloadFormat::Discord),
                ..EndpointChange::default()
            },
            &admin,
        )
        .await
        .expect("patch to discord")
        .expect("endpoint exists");
    assert_eq!(patched.payload_format, WebhookPayloadFormat::Discord);

    assert!(
        test.note_webhook_test(&id, &new_id(), &admin)
            .await
            .expect("note test")
            .is_some()
    );
    let now = test.clock().now_millis();
    let claimed = test
        .system()
        .claim_webhook_deliveries(
            now + 1000,
            now + 60_000,
            ClaimLimits {
                rows: 4,
                per_endpoint: 2,
                per_org: 4,
            },
        )
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].payload_format, WebhookPayloadFormat::Discord);
    test.teardown().await;
}
