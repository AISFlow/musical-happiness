//! Whom a sign-in lets in: nobody new into an organization closed to newcomers, nobody
//! into one that is not in use, nobody from another site, after too many tries or by
//! the identity of a deleted account. And what the login page learns, and which parts
//! of the name the first sign-in takes.

use fvoci_model::{LoginOptions, NameShown, OidcProvider, new_id};
use fvoci_store::testing::time_sql;
use reqwest::StatusCode;

use super::{
    Browser, Newcomers, Outcome, Scene, delete_account, execute, names_of, org_of, set_provider,
    settings, with_key_and_private_addresses,
};
use crate::common::Setup;
use crate::fake_oidc::{FakeProvider, Person};

/// An organization that lets nobody in by its provider refuses whoever has no account
/// there, and lets in its members.
#[tokio::test]
async fn an_organization_closed_to_newcomers_refuses_them() {
    let scene = Scene::without_a_provider().await;
    let close = async || -> OidcProvider {
        let closed = settings(&scene.fake, Newcomers::Refused);
        scene.ts.client.put(&scene.path(), &closed).await.ok_json()
    };
    assert!(!close().await.auto_join);
    let newcomer = Person::new("subject-new", "new@example.com");
    let refused = scene.sign_in_as(newcomer).await;
    assert_eq!(refused, Outcome::refused("oidc-join-closed"));
    assert_eq!(scene.identities().await, 0);

    // Open, the person comes in; closed again, the member still does.
    scene.set_provider().await;
    scene.sign_in().await.token();
    close().await;
    scene.sign_in().await.token();
    scene.end().await;
}

/// The login page learns an organization's name and whether it has a provider: of the
/// one it names, or of the only one of the server; of nothing else.
#[tokio::test]
async fn the_login_page_learns_of_the_organization_it_names_only() {
    let scene = Scene::without_a_provider().await;
    let organization = async |query: &str| {
        let options = format!("/login-options{query}");
        let options = scene.ts.anonymous().get(&options).await;
        options.ok_json::<LoginOptions>().organization
    };
    let only = organization("").await.expect("the only one");
    assert_eq!((&only.id, only.oidc), (&scene.org_id, false));
    scene.set_provider().await;
    let named = organization(&format!("?org={}", scene.org_id)).await;
    let named = named.expect("the named one");
    assert_eq!((&named.id, named.oidc), (&scene.org_id, true));
    for nothing in [&new_id(), "x", fvoci_store::SYSTEM_ORG_ID] {
        let nothing = organization(&format!("?org={nothing}")).await;
        assert_eq!(nothing, None);
    }
    scene.end().await;
}

/// A sign-in started by a page of another site is not started: such a page could send
/// a browser through a provider of its own choosing and back signed in to an account
/// of its choosing. The start is a request of the login page, behind the API's defence
/// against forgery, whatever the browser says of where it comes from; the page's own
/// request starts one.
#[tokio::test]
async fn a_sign_in_is_not_started_from_another_site() {
    let scene = Scene::start().await;
    let Browser { http, base_url, .. } = &scene.browser;
    let start = format!("{base_url}/api/v1/auth/oidc/start?org={}", scene.org_id);
    for site in ["cross-site", "same-site", "same-origin", "none"] {
        for (request, status) in [
            (http.get(&start), StatusCode::METHOD_NOT_ALLOWED),
            // No header of the page.
            (http.post(&start), StatusCode::FORBIDDEN),
        ] {
            let answer = request.header("Sec-Fetch-Site", site).send().await;
            let answer = answer.expect("an answer");
            assert_eq!(answer.status(), status, "{site}");
            let cookie = answer.headers().get(reqwest::header::SET_COOKIE);
            assert!(cookie.is_none(), "{site}: no sign-in was started");
        }
    }
    let returning = scene.go_to_provider().await;
    assert!(
        returning.cookie.is_some(),
        "the page's own request starts one"
    );
    scene.end().await;
}

/// An organization that is not in use lets nobody sign in through its provider.
#[tokio::test]
async fn an_organization_not_in_use_lets_nobody_in() {
    let scene = Scene::start().await;
    let started = scene.go_to_provider().await;
    let (now, org_id) = (time_sql(1), &scene.org_id);
    let deleted = format!("UPDATE organizations SET deleted_at = {now} WHERE id = '{org_id}'");
    execute(&scene.ts, &deleted).await;
    let refused = Outcome::refused("oidc-unavailable");
    let under_way = scene.browser.come_back(&started).await;
    assert_eq!(under_way, refused, "a sign-in under way");
    assert_eq!(scene.sign_in().await, refused, "a new one");
    assert_eq!(scene.identities().await, 0);
    scene.end().await;
}

/// Sign-ins are counted against the address they come from, as logins are: past the
/// limit, a start is answered 429, the problem `rate-limited`, which the page tells as
/// too many tries.
#[tokio::test]
async fn too_many_sign_ins_from_one_address_are_refused() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(|config| {
            with_key_and_private_addresses(config);
            config.login_address_attempts_per_minute = 12;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let browser = Browser::new(&ts, &fake);
    let mut refused = None;
    for _ in 0..13 {
        if let Err(refusal) = browser.go_to_provider(&org_id).await {
            refused = Some(refusal);
            break;
        }
    }
    assert_eq!(refused.as_deref(), Some("rate-limited"));
    ts.teardown().await;
    fake.stop();
}

/// The identity of an account that is deleted signs nobody in, and makes no account
/// anew.
#[tokio::test]
async fn the_identity_of_a_deleted_account_lets_nobody_in() {
    let scene = Scene::start().await;
    let gone = Person::new("subject-gone", "gone@example.com");
    let me = scene.account_of(gone).await;
    delete_account(&scene.ts, &me.id).await;
    let users_before = scene.users().await;
    let refused = Outcome::refused("oidc-unavailable");
    assert_eq!(scene.sign_in().await, refused);
    assert_eq!(scene.users().await, users_before, "no account was made");
    assert_eq!(scene.identities().await, 1);
    scene.end().await;
}

/// The first sign-in fills the parts of the name from what the provider gives; a part
/// the provider gives that a person may not give is left empty. The account is shown by
/// the parts when both came through, else by the provider's whole name. A later
/// sign-in changes nothing of the name: it is the person's.
#[tokio::test]
async fn the_first_sign_in_takes_the_parts_of_the_name_and_later_ones_leave_them() {
    let scene = Scene::start().await;
    let named = |who: &str, given: &str, family: &str| {
        let email = format!("{who}@example.com");
        let mut person = Person::new(&format!("subject-{who}"), &email);
        person.given_name = Some(given.to_owned());
        person.family_name = Some(family.to_owned());
        person
    };
    // A family name that turns the text around is none, and half a name is not shown.
    let me = scene.account_of(named("kim", " 영환 ", "김\u{202E}")).await;
    assert_eq!(names_of(&me), ["영환", "", "Person subject-kim"]);
    assert_eq!(me.display_name, "Person subject-kim");

    let lee = scene.account_of(named("lee", "서연", "이")).await;
    let shown = (lee.name.name_shown, lee.display_name.as_str());
    assert_eq!(shown, (NameShown::Name, "이서연"), "shown by both parts");

    let after = scene.account_of(named("kim", "Other", "Name")).await;
    assert_eq!(after.id, me.id);
    assert_eq!(after.name, me.name, "the name stays the person's");
    scene.end().await;
}
