//! Signing in through a provider under the plans (`entitlements` on): taking only such
//! sessions is begun only where the plan lets it (`can_require_sso`), and once begun it
//! stays when the plan no longer lets it, until an administrator ends it. A newcomer
//! through the provider of a full organization is sent back to the login page with
//! `plan-limit`, and no account is made.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TestServer};
use crate::fake_oidc::{FakeProvider, Person};
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, grant, on, operator, set_plan};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::sso_carry_over::{Moved, Visitor, held_page, moved_with};

/// A server with the plans on, its organization's provider the fake one.
async fn server_on(fake: &FakeProvider) -> (TestServer, String) {
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    ts.app
        .store()
        .system()
        .execute_unchecked("UPDATE users SET email_verified_at = created_at WHERE email <> ''")
        .await
        .expect("fixture accounts have verified addresses");
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, fake).await;
    (ts, org_id)
}

/// FREE does not let an organization take only its provider's sessions; ENTERPRISE
/// does, and what was begun stays on FREE again, and goes off, and is not begun anew.
#[tokio::test]
async fn sso_is_begun_where_the_plan_lets_it_and_stays_when_it_no_longer_does() {
    let fake = FakeProvider::start().await;
    let (ts, org_id) = server_on(&fake).await;
    let admin = admin_through_provider(&ts, &fake, &org_id).await;
    let operator = operator(&ts, &ts.client).await;

    let refused = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    check_plan_limit(&refused, "can_require_sso");

    let enterprise = json!({"tier": "enterprise", "reason": "a contract"});
    grant(&operator, &org_id, &enterprise).await.check_ok();
    require_sso(&admin, &org_id, &fake, Passwords::Refused)
        .await
        .check_ok();

    let free = json!({"tier": "free", "reason": "the contract ended"});
    grant(&operator, &org_id, &free).await.check_ok();
    let kept = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    kept.check_ok();
    assert_eq!(kept.value()["ssoRequired"], json!(true), "it stays");
    let ended = require_sso(&admin, &org_id, &fake, Passwords::Taken).await;
    ended.check_ok();
    assert_eq!(ended.value()["ssoRequired"], json!(false), "it goes off");
    check_plan_limit(
        &require_sso(&admin, &org_id, &fake, Passwords::Refused).await,
        "can_require_sso",
    );

    ts.teardown().await;
}

/// A newcomer through the provider of an organization that has the members its plan
/// lets it have is refused, and no account is made of them.
#[tokio::test]
async fn a_newcomer_to_a_full_organization_is_refused_at_the_login_page() {
    let fake = FakeProvider::start().await;
    let (ts, org_id) = server_on(&fake).await;
    set_plan(&ts, "max_members", "2").await;
    let count = async || {
        ts.app
            .store()
            .count_rows("users")
            .await
            .expect("the users are counted")
    };
    let before = count().await;

    fake.sign_in_as(Person::new("subject-newcomer", "newcomer@example.com"));
    assert_eq!(
        Browser::new(&ts, &fake).sign_in(&org_id).await,
        Outcome::Refused("plan-limit".to_owned())
    );
    assert_eq!(count().await, before, "no account is made");

    ts.teardown().await;
}

/// A held sign-in (the organization moved to another provider) that would end in a
/// newcomer of a full organization is refused as the plan's: 403 `plan_limit` naming
/// the members, as every other way in says it.
#[tokio::test]
async fn a_held_newcomer_to_a_full_organization_is_refused_by_the_plan() {
    let (old, new) = (FakeProvider::start().await, FakeProvider::start().await);
    let Moved { ts, org_id, .. } = moved_with(&old, &new, on).await;
    set_plan(
        &ts,
        "max_members",
        "(SELECT count(*) FROM organization_members AS m \
         WHERE m.org_id = org_entitlements.org_id)",
    )
    .await;
    let newcomer = Visitor::new(&ts, &[&old, &new]);
    new.sign_in_as(Person::new("a newcomer", "newcomer@new.example.com"));
    assert_eq!(newcomer.sign_in(&org_id).await, held_page(&org_id));

    let refused = newcomer
        .post(&format!("/auth/oidc/held/sign-in?org={org_id}"))
        .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let problem: Value = refused.json().await.expect("a problem");
    assert_eq!(
        (&problem["reason"], &problem["capability"]),
        (&json!("plan_limit"), &json!("max_members")),
        "{problem}"
    );

    ts.teardown().await;
    old.stop();
    new.stop();
}
