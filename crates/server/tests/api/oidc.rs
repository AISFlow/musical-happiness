//! Signing in through an organization's `OpenID Connect` provider, against the fake
//! provider of the tests: the provider's settings, the first sign-in and the next, the
//! forgeries that are refused, the accounts that are not joined, and the defences of
//! the requests to the provider.

use base64::Engine as _;
use fvoci_model::{
    LoginOptions, NameShown, OidcProvider, OidcStart, User, UserWorkspace, Workspace, new_id,
};
use fvoci_server::app::secret_context;
use fvoci_server::auth::sealed::SecretKey;
use fvoci_server::auth::secret::token_digest;
use fvoci_server::config::Configuration;
use fvoci_store::StoredProvider;
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{
    ApiResponse, ORG_NAME, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer, USER1_USERNAME,
};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Forgery, Person};
use fvoci_store::testing::time_sql;

/// The key the test servers seal with.
pub(crate) fn secret_key() -> SecretKey {
    SecretKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([42_u8; 32]))
        .expect("a key")
}

pub(crate) fn with_key_and_private_addresses(config: &mut Configuration) {
    config.secret_key = Some(secret_key());
    config.oidc_allow_private_addresses = true;
}

/// A server that reaches the fake provider, with `user1`, who administers the
/// organization, and `user2`, a member.
pub(crate) async fn server_for(fake: &FakeProvider) -> TestServer {
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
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
    ts
}

/// The organization of the test server.
pub(crate) async fn org_of(ts: &TestServer) -> String {
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    workspaces
        .first()
        .expect("user1 is in a workspace")
        .org_id
        .clone()
}

/// Whether the organization lets newcomers in through its provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Newcomers {
    Welcome,
    Refused,
}

/// The settings of the fake provider, with the client secret.
fn settings(fake: &FakeProvider, newcomers: Newcomers) -> serde_json::Value {
    json!({
        "issuer": fake.issuer,
        "clientId": CLIENT_ID,
        "clientSecret": CLIENT_SECRET,
        "autoJoin": newcomers == Newcomers::Welcome,
    })
}

/// Sets the fake provider as the organization's.
pub(crate) async fn set_provider(
    ts: &TestServer,
    org_id: &str,
    fake: &FakeProvider,
) -> OidcProvider {
    ts.client
        .put(
            &format!("/org/{org_id}/oidc"),
            &settings(fake, Newcomers::Welcome),
        )
        .await
        .ok_json()
}

/// What a sign-in came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// A session, with its token.
    SignedIn(String),
    /// The login page, with the name of what went wrong.
    Refused(String),
}

impl Outcome {
    pub(crate) fn token(&self) -> &str {
        match self {
            Self::SignedIn(token) => token,
            Self::Refused(name) => panic!("the sign-in was refused: {name}"),
        }
    }

    /// The sign-in that was refused as `name`.
    fn refused(name: &str) -> Self {
        Self::Refused(name.to_owned())
    }
}

/// A browser: it follows no redirect by itself, keeps the cookie of a sign-in, and
/// trusts the fake provider's certificate.
pub(crate) struct Browser {
    http: reqwest::Client,
    base_url: String,
    server_url: String,
}

/// A sign-in on its way back from the provider: the path of the server it comes back
/// to, and the browser's cookie.
#[derive(Debug, Clone)]
struct Returning {
    path: String,
    cookie: Option<String>,
}

impl Browser {
    pub(crate) fn new(ts: &TestServer, fake: &FakeProvider) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .tls_certs_merge([
                reqwest::Certificate::from_der(&fake.certificate_der).expect("a certificate")
            ])
            .build()
            .expect("a client");
        Self {
            http,
            base_url: ts.base_url.clone(),
            server_url: ts.app.config().server_url.clone(),
        }
    }

    /// Starts a sign-in for the organization as the login page does, and lets the
    /// provider answer: the way back to the server, or the name of the problem the
    /// start was refused with.
    async fn go_to_provider(&self, org_id: &str) -> Result<Returning, String> {
        let start = format!("{}/api/v1/auth/oidc/start?org={org_id}", self.base_url);
        let started = self.http.post(start);
        let started = started.header("X-Requested-With", "XMLHttpRequest").send();
        let started = started.await.expect("the server answers");
        let cookie = cookie_of(&started, "fvoci_oidc=");
        if !started.status().is_success() {
            let problem: serde_json::Value = started.json().await.expect("a problem");
            let name = problem["type"].as_str().expect("its type");
            assert!(cookie.is_none(), "a refused start sets no cookie");
            return Err(name.trim_start_matches("/problems/").to_owned());
        }
        let started: OidcStart = started.json().await.expect("where the browser goes");
        let authorized = self.http.get(&started.authorization_url).send().await;
        let authorized = authorized.expect("the provider answers");
        assert_eq!(authorized.status(), StatusCode::FOUND, "it sends back");
        let back = location_of(&authorized);
        let path = back
            .strip_prefix(self.server_url.trim_end_matches('/'))
            .unwrap_or_else(|| panic!("{back} is under the server's address"))
            .to_owned();
        assert!(
            path.starts_with("/api/v1/auth/oidc/callback/"),
            "back to the organization's address: {path}"
        );
        Ok(Returning { path, cookie })
    }

    /// Comes back to the server.
    async fn come_back(&self, returning: &Returning) -> Outcome {
        let mut request = self
            .http
            .get(format!("{}{}", self.base_url, returning.path));
        if let Some(cookie) = &returning.cookie {
            request = request.header("Cookie", format!("fvoci_oidc={cookie}"));
        }
        let answer = request.send().await.expect("the server answers");
        assert_eq!(answer.status(), StatusCode::SEE_OTHER, "a return sends on");
        let location = location_of(&answer);
        let cleared = cookies_of(&answer)
            .any(|cookie| cookie.starts_with("fvoci_oidc=;") && cookie.contains("Max-Age=0"));
        assert!(cleared, "the cookie of the sign-in is cleared");
        if let Some(name) = refusal_of(&location) {
            return Outcome::Refused(name);
        }
        let web_app = format!("{}/", self.server_url.trim_end_matches('/'));
        assert_eq!(location, web_app, "to the web app");
        Outcome::SignedIn(cookie_of(&answer, "fvoci_session=").expect("the session cookie is set"))
    }

    pub(crate) async fn sign_in(&self, org_id: &str) -> Outcome {
        match self.go_to_provider(org_id).await {
            Ok(returning) => self.come_back(&returning).await,
            Err(name) => Outcome::Refused(name),
        }
    }
}

/// The cookies a response sets.
fn cookies_of(response: &reqwest::Response) -> impl Iterator<Item = &str> {
    let cookies = response.headers().get_all(reqwest::header::SET_COOKIE);
    cookies.iter().filter_map(|value| value.to_str().ok())
}

/// The value of the cookie `name` (with its `=`) that a response sets, if it does.
fn cookie_of(response: &reqwest::Response, name: &str) -> Option<String> {
    cookies_of(response)
        .find_map(|cookie| cookie.split(';').next()?.strip_prefix(name))
        .map(str::to_owned)
}

fn location_of(response: &reqwest::Response) -> String {
    response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("a Location header")
        .to_owned()
}

/// The name in `oidc_error` of an address of the login page; `None` for another
/// address.
fn refusal_of(location: &str) -> Option<String> {
    let (_, query) = location.split_once("/login?")?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("oidc_error="))
        .map(str::to_owned)
}

/// The provider `issuer` of the organization as the store has it, its secret sealed for
/// the organization `sealed_for`.
fn stored_provider(org_id: &str, issuer: &str, sealed_for: &str) -> StoredProvider {
    let context = secret_context(sealed_for, issuer, CLIENT_ID);
    StoredProvider {
        id: String::new(),
        org_id: org_id.to_owned(),
        issuer: issuer.to_owned(),
        client_id: CLIENT_ID.to_owned(),
        sealed_client_secret: secret_key().seal(CLIENT_SECRET, &context),
        auto_join: true,
        enabled: true,
        created_at: 0,
        updated_at: 0,
        sso_required: false,
        revision: 0,
    }
}

/// Stores a provider past the route and its checks.
async fn store_provider(ts: &TestServer, provider: &StoredProvider) -> StoredProvider {
    let store = ts.app.store().for_org(&provider.org_id);
    let store = store.expect("an identifier");
    let stored = store.put_oidc_provider(provider).await;
    stored.expect("the provider is stored")
}

/// Stores a second organization, `theirs`, with one workspace: their identifiers.
async fn another_organization(ts: &TestServer) -> (String, String) {
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let made = store.create_organization("theirs", &workspace).await;
    (made.expect("a second organization"), workspace.id)
}

/// Runs a statement past the walls of the organizations.
async fn execute(ts: &TestServer, statement: &str) {
    let done = ts.app.store().system().execute_unchecked(statement).await;
    done.expect("the store takes the statement");
}

/// A server whose organization has the fake provider, and a browser before it.
struct Scene {
    fake: FakeProvider,
    ts: TestServer,
    org_id: String,
    browser: Browser,
}

impl Scene {
    /// A scene whose organization has no provider yet.
    async fn without_a_provider() -> Self {
        let fake = FakeProvider::start().await;
        let ts = server_for(&fake).await;
        let org_id = org_of(&ts).await;
        let browser = Browser::new(&ts, &fake);
        Self {
            fake,
            ts,
            org_id,
            browser,
        }
    }

    async fn start() -> Self {
        let scene = Self::without_a_provider().await;
        scene.set_provider().await;
        scene
    }

    async fn set_provider(&self) -> OidcProvider {
        set_provider(&self.ts, &self.org_id, &self.fake).await
    }

    /// The path of the provider's settings.
    fn path(&self) -> String {
        format!("/org/{}/oidc", self.org_id)
    }

    /// Asks to change the provider to the fake one with `client` and these settings.
    async fn put(&self, client: &str, others: serde_json::Value) -> ApiResponse {
        let mut settings = others;
        settings["issuer"] = json!(self.fake.issuer);
        settings["clientId"] = json!(client);
        self.ts.client.put(&self.path(), &settings).await
    }

    /// Signs in as whoever the provider answers with.
    async fn sign_in(&self) -> Outcome {
        self.browser.sign_in(&self.org_id).await
    }

    async fn sign_in_as(&self, person: Person) -> Outcome {
        self.fake.sign_in_as(person);
        self.sign_in().await
    }

    /// Signs in as `person`, and answers with their account.
    async fn account_of(&self, person: Person) -> User {
        let signed_in = self.sign_in_as(person).await;
        self.ts.client_with_token(signed_in.token()).me().await
    }

    async fn go_to_provider(&self) -> Returning {
        let started = self.browser.go_to_provider(&self.org_id).await;
        started.expect("the sign-in is started")
    }

    async fn identities(&self) -> i64 {
        let identities = self.ts.app.store().count_rows("user_identities").await;
        identities.expect("the identities are counted")
    }

    async fn users(&self) -> i64 {
        let users = self.ts.app.store().count_rows("users").await;
        users.expect("the users are counted")
    }

    /// The addresses the providers gave for an account.
    async fn provider_emails(&self, user_id: &str) -> Vec<String> {
        let emails = self.ts.app.store().provider_emails(user_id).await;
        emails.expect("the identities are read")
    }

    /// The provider that opened the session of `token`; none if a password did.
    async fn provider_of_the_session(&self, token: &str) -> Option<String> {
        let digest = token_digest(token);
        let session = self.ts.app.store().get_session(&digest, 0, 0).await;
        let session = session.expect("the session is stored");
        assert_eq!(
            session.login.is_some(),
            session.login_provider_id().is_some(),
            "a login names its provider"
        );
        session.login_provider_id().map(str::to_owned)
    }

    async fn end(self) {
        self.ts.teardown().await;
        self.fake.stop();
    }
}

/// The first sign-in makes an account with no password, in the organization and its
/// default workspace, and opens a session made through the provider; the next sign-in
/// is into the same account.
#[tokio::test]
async fn the_first_sign_in_makes_an_account_and_the_next_finds_it() {
    let scene = Scene::without_a_provider().await;
    let provider = scene.set_provider().await;
    assert!(provider.enabled && provider.auto_join, "{provider:?}");
    let ts = &scene.ts;

    let mut person = Person::new("subject-ada", "ada@example.com");
    person.preferred_username = Some("ada".to_owned());
    let first = scene.sign_in_as(person).await;
    let client = ts.client_with_token(first.token());
    let me = client.me().await;
    let names = (me.username.as_str(), me.display_name.as_str());
    assert_eq!(names, ("ada", "Person subject-ada"));
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let default = |one: &UserWorkspace| one.id == ROOT_WORKSPACE_ID && one.org_id == scene.org_id;
    assert!(workspaces.iter().any(default), "a member: {workspaces:?}");
    let own = crate::own_space::own_workspace(&client).await;
    assert_ne!(
        own.org_id, scene.org_id,
        "and the account has its own space"
    );
    let stored = ts.app.store().get_user_by_id(&me.id).await;
    let stored = stored.expect("the account is stored");
    assert_eq!(stored.email, "", "no address of its own");
    let emails = scene.provider_emails(&me.id).await;
    assert_eq!(emails, ["ada@example.com"], "kept with the identity");
    assert_eq!(stored.password_hash, "", "no password");
    assert!(!stored.is_admin, "no administrator of the server");
    let provider_id = scene.provider_of_the_session(first.token()).await;
    let provider_id = provider_id.expect("the session names its provider");
    assert!(fvoci_model::is_id(&provider_id), "{provider_id}");

    let second = scene.sign_in().await;
    assert_ne!(second.token(), first.token(), "a session of its own");
    let again = ts.client_with_token(second.token()).me().await;
    assert_eq!(again.id, me.id, "the same account");
    assert_eq!(scene.identities().await, 1);

    // A password login is a session without a provider.
    let by_password = ts.login(USER1_USERNAME, PASSWORD).await.token;
    assert_eq!(scene.provider_of_the_session(&by_password).await, None);

    // Where the account's data came from: the organization it signed in to through the
    // provider, named as it was then, whatever it is named later.
    let renamed = "UPDATE organizations SET name = 'Renamed Co'";
    let renamed = ts.app.store().execute_unchecked(renamed).await;
    renamed.expect("the organization is renamed");
    let exported: serde_json::Value = client.get("/users/me/personal-data").await.ok_json();
    let sources = &exported["collectionNotice"]["sources"];
    assert_eq!(sources.as_array().map(Vec::len), Some(1), "{sources}");
    assert_eq!(sources[0]["kind"], json!("oidc"), "{sources}");
    assert_eq!(sources[0]["organization"], json!(ORG_NAME), "{sources}");
    scene.end().await;
}

/// An account that was made with no password is not signed in to by any password.
#[tokio::test]
async fn an_account_without_a_password_takes_no_password() {
    let scene = Scene::start().await;
    let mut person = Person::new("subject-nopw", "nopw@example.com");
    person.preferred_username = Some("nopw".to_owned());
    scene.sign_in_as(person).await.token();

    let argon2 = "$argon2id$v=19$m=19456,t=2,p=1$";
    for password in ["", " ", "nopw", "Pa$$word", argon2] {
        for name in ["nopw", "nopw@example.com"] {
            let login = json!({ "email": name, "password": password });
            let refused = scene.ts.anonymous().post("/login", &login).await;
            refused.check_unauthorized();
            assert_eq!(refused.error_reason(), "invalid_credentials", "{login}");
        }
    }
    scene.end().await;
}

/// A sign-in that does not come back as it went is refused, and makes no account: a
/// `state` that is none of the server's, one used twice, one that comes back to
/// another browser, and an ID token with another audience, issuer or nonce, that
/// expired, that another key signed, or that is not signed.
#[tokio::test]
async fn forgeries_are_refused() {
    let scene = Scene::start().await;
    let browser = &scene.browser;
    let mallory = Person::new("subject-mallory", "mallory@example.com");
    scene.fake.sign_in_as(mallory);
    let users_before = scene.users().await;
    let invalid_state = Outcome::refused("oidc-state-invalid");

    // A state that is none of the server's.
    let mut wrong = scene.go_to_provider().await;
    let (path, _) = wrong.path.split_once("&state=").expect("a state");
    wrong.path = format!("{path}&state={}", new_id());
    let answer = browser.come_back(&wrong).await;
    assert_eq!(answer, invalid_state, "a state of nothing");

    // Used twice: the second return finds nothing.
    let returning = scene.go_to_provider().await;
    let first = browser.come_back(&returning).await;
    let replayed = browser.come_back(&returning).await;
    assert_eq!(replayed, invalid_state, "a state used again");
    scene.ts.client_with_token(first.token()).me().await;

    // Another browser: without the cookie, or with another one. It takes nothing:
    // the browser that started the sign-in still ends it.
    for cookie in [None, Some(new_id())] {
        let returning = scene.go_to_provider().await;
        let mut other = returning.clone();
        other.cookie = cookie.clone();
        let answer = browser.come_back(&other).await;
        assert_eq!(answer, invalid_state, "the cookie {cookie:?}");
        browser.come_back(&returning).await.token();
    }

    let eve = Person::new("subject-eve", "eve@example.com");
    scene.fake.sign_in_as(eve);
    let users_now = scene.users().await;
    for forgery in [
        Forgery::Audience,
        Forgery::AudienceNotText,
        Forgery::Issuer,
        Forgery::Expired,
        Forgery::Nonce,
        Forgery::OtherKey,
        Forgery::AlgNone,
        Forgery::UnknownCritical,
    ] {
        scene.fake.forge(forgery);
        let answer = scene.sign_in().await;
        assert_eq!(
            answer,
            Outcome::refused("oidc-token-invalid"),
            "{forgery:?}"
        );
    }
    assert_eq!(scene.users().await, users_now, "no account of eve");
    assert_eq!(users_now, users_before + 1, "mallory's, who went through");
    scene.fake.forge(Forgery::None);
    scene.sign_in().await.token();
    scene.end().await;
}

/// Somebody who signs in for the first time with the email address of an account, in
/// any letter case, is refused and not joined to it; an address the provider did not
/// check, one it does not say it checked (`H-8`), and none, are refused too.
#[tokio::test]
async fn an_email_address_of_another_account_is_not_joined() {
    let scene = Scene::start().await;
    let ts = &scene.ts;
    let users_before = scene.users().await;
    let person = |email: Option<&str>, email_verified: Option<bool>| {
        let mut person = Person::new(&format!("subject-{email:?}"), "x@example.com");
        person.email = email.map(str::to_owned);
        person.email_verified = email_verified;
        person
    };
    let checked = Person::new("subject", "x@example.com").email_verified;
    for (person, refusal) in [
        (
            person(Some("user1@sample.com"), checked),
            "oidc-email-taken",
        ),
        (
            person(Some("USER1@Sample.com"), checked),
            "oidc-email-taken",
        ),
        (
            person(Some("no@example.com"), Some(false)),
            "oidc-email-unverified",
        ),
        (
            person(Some("omitted@example.com"), None),
            "oidc-email-unverified",
        ),
        (person(None, checked), "oidc-email-missing"),
    ] {
        let case = format!("{person:?}");
        let answer = scene.sign_in_as(person).await;
        assert_eq!(answer, Outcome::refused(refusal), "{case}");
    }
    assert_eq!(scene.users().await, users_before, "no account was made");
    assert_eq!(scene.identities().await, 0, "and no identity");

    // An unverified local address entered while mail is disabled (`email_verified_at = 0`)
    // cannot squat and block a verified OIDC user's first sign-in (`H-3`).
    let address = "ceo@victim.example";
    let squatter = ts.register_and_login("unverified-squatter", address, PASSWORD);
    let squatter = squatter.await.me().await;
    let ceo = scene
        .account_of(Person::new("subject-real-ceo", address))
        .await;
    assert_ne!(ceo.id, squatter.id, "an account of their own");

    // The account is untouched: its password still signs in.
    ts.login(USER1_USERNAME, PASSWORD).await;
    scene.end().await;
}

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

/// The provider's settings are for the organization's administrators: a member, a
/// stranger and an organization that is not there are told 404, a request without a
/// session 401.
#[tokio::test]
async fn only_an_administrator_of_the_organization_reaches_its_provider() {
    let scene = Scene::without_a_provider().await;
    let (admin, member) = (&scene.ts.client, &scene.ts.client2);
    let path = scene.path();
    admin.get(&path).await.check_not_found();
    scene.set_provider().await;
    admin.get(&path).await.check_ok();

    member.get(&path).await.check_not_found();
    let settings = settings(&scene.fake, Newcomers::Welcome);
    member.put(&path, &settings).await.check_not_found();
    member.delete(&path).await.check_not_found();
    scene.ts.anonymous().get(&path).await.check_unauthorized();
    for other in [&new_id(), "not-an-id", fvoci_store::SYSTEM_ORG_ID] {
        let other = format!("/org/{other}/oidc");
        admin.get(&other).await.check_not_found();
    }
    admin.get(&path).await.check_ok();
    admin.delete(&path).await.check_no_content();
    admin.get(&path).await.check_not_found();
    admin.delete(&path).await.check_no_content();
    let refused = Outcome::refused("oidc-unavailable");
    assert_eq!(scene.sign_in().await, refused, "no provider, no sign-in");
    scene.end().await;
}

/// The client secret is stored sealed, and no answer has it.
#[tokio::test]
async fn the_client_secret_is_sealed_and_never_answered() {
    let scene = Scene::without_a_provider().await;
    let settings = settings(&scene.fake, Newcomers::Welcome);
    let put = scene.ts.client.put(&scene.path(), &settings).await;
    let got = scene.ts.client.get(&scene.path()).await;
    for answer in [&put, &got] {
        assert!(!answer.text().contains(CLIENT_SECRET), "{}", answer.text());
        let provider: OidcProvider = answer.ok_json();
        assert!(provider.has_client_secret);
        assert_eq!(provider.client_id, CLIENT_ID);
        let callback = "http://localhost:8000/api/v1/auth/oidc/callback/";
        let redirect_uri = &provider.redirect_uri;
        assert!(redirect_uri.starts_with(callback), "{redirect_uri}");
    }
    let stored = stored(&scene).await;
    let sealed = &stored.sealed_client_secret;
    assert!(
        sealed.starts_with("v1.") && !sealed.contains(CLIENT_SECRET) && !sealed.contains("secret"),
        "stored sealed, and not as it was given"
    );
    assert!(!format!("{stored:?}").contains(sealed));

    // Left out, the secret stays; the sign-in uses it.
    let kept: OidcProvider = scene.put(CLIENT_ID, json!({})).await.ok_json();
    assert!(kept.has_client_secret);
    scene.sign_in().await.token();
    // The empty string stores none, and the provider refuses the client then.
    let none = scene.put(CLIENT_ID, json!({ "clientSecret": "" })).await;
    assert!(!none.ok_json::<OidcProvider>().has_client_secret);
    let refused = Outcome::refused("oidc-token-refused");
    assert_eq!(scene.sign_in().await, refused);
    scene.end().await;
}

/// The organization's provider as the store has it.
async fn stored(scene: &Scene) -> StoredProvider {
    let store = scene.ts.app.store().for_org(&scene.org_id);
    let provider = store.expect("an identifier").oidc_provider().await;
    provider.expect("read").expect("stored")
}

/// A server that may not reach a provider at a private address, with a key to seal with
/// or without one.
async fn guarded_server(fake: &FakeProvider, key: Option<SecretKey>) -> TestServer {
    Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(move |config| config.secret_key = key)
        .start()
        .await
        .init_basic()
        .await
}

/// Without a key to seal with, no provider is stored.
#[tokio::test]
async fn without_a_secret_key_no_provider_is_stored() {
    let fake = FakeProvider::start().await;
    let ts = guarded_server(&fake, None).await;
    let path = format!("/org/{}/oidc", org_of(&ts).await);
    let settings = settings(&fake, Newcomers::Welcome);
    let refused = ts.client.put(&path, &settings).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "secret_key_required");
    ts.client.get(&path).await.check_not_found();
    ts.teardown().await;
    fake.stop();
}

/// A provider at an address that is not public is neither stored nor signed in
/// through unless the configuration lets it be; the issuer must be what the provider
/// says it is; a redirect is not followed.
#[tokio::test]
async fn a_provider_is_reached_only_where_it_may_be() {
    let fake = FakeProvider::start().await;
    let ts = guarded_server(&fake, Some(secret_key())).await;
    let org_id = org_of(&ts).await;
    let path = format!("/org/{org_id}/oidc");
    let issuer = &fake.issuer;
    let by_name = issuer.replace("https://127.0.0.1", "https://localhost");
    for (issuer, field_reason) in [
        (issuer, "oidc_issuer_unverified"),
        (&by_name, "oidc_issuer_unverified"),
        (&issuer.replace("https://", "http://"), "invalid_format"),
    ] {
        let settings = json!({ "issuer": issuer, "clientId": CLIENT_ID, "clientSecret": "x" });
        let refused = ts.client.put(&path, &settings).await;
        refused.check_bad_request();
        assert_eq!(refused.refused_at(), "/issuer", "{issuer}");
        let text = refused.text();
        assert!(text.contains(field_reason), "{issuer}: {text}");
    }
    ts.client.get(&path).await.check_not_found();

    // Stored past the check, as by a server that let it, it is not signed in through.
    store_provider(&ts, &stored_provider(&org_id, issuer, &org_id)).await;
    let refused = Browser::new(&ts, &fake).sign_in(&org_id).await;
    assert_eq!(refused, Outcome::refused("oidc-unavailable"));
    ts.teardown().await;

    // Allowed to reach it: an issuer that is not the provider's own, and a discovery
    // document that redirects, are refused.
    let ts = server_for(&fake).await;
    let path = format!("/org/{}/oidc", org_of(&ts).await);
    let another = json!({ "issuer": format!("{issuer}/"), "clientId": CLIENT_ID });
    let another = ts.client.put(&path, &another).await;
    fake.redirect_discovery();
    let redirected = settings(&fake, Newcomers::Welcome);
    let redirected = ts.client.put(&path, &redirected).await;
    for (refused, why) in [(another, "another issuer"), (redirected, "status 302")] {
        assert_eq!(refused.error_reason(), "oidc_issuer_unverified");
        assert!(refused.text().contains(why), "{}", refused.text());
    }
    ts.client.get(&path).await.check_not_found();
    ts.teardown().await;
    fake.stop();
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

/// A sign-in started for one organization lets into that organization only, and its
/// session names that organization's provider.
#[tokio::test]
async fn a_sign_in_lets_into_the_organization_it_was_started_for() {
    let scene = Scene::start().await;
    let (ts, issuer) = (&scene.ts, &scene.fake.issuer);
    let (theirs, their_workspace) = another_organization(ts).await;
    let their_provider = stored_provider(&theirs, issuer, &theirs);
    let their_provider = store_provider(ts, &their_provider).await;

    let person = Person::new("subject-theirs", "theirs@example.com");
    scene.fake.sign_in_as(person);
    let signed_in = scene.browser.sign_in(&theirs).await;
    let client = ts.client_with_token(signed_in.token());
    let (workspaces, _own) = crate::own_space::workspaces_and_own(&client).await;
    let workspaces = workspaces.iter().map(|one| (&one.org_id, &one.id));
    let workspaces: Vec<_> = workspaces.collect();
    assert_eq!(workspaces, [(&theirs, &their_workspace)], "theirs only");
    let through = scene.provider_of_the_session(signed_in.token()).await;
    assert_eq!(through.as_ref(), Some(&their_provider.id));

    // A secret sealed for one organization does not open for the other.
    let sealed_for_ours = stored_provider(&theirs, issuer, &scene.org_id);
    let resealed = StoredProvider {
        sealed_client_secret: sealed_for_ours.sealed_client_secret,
        ..their_provider
    };
    store_provider(ts, &resealed).await;
    let refused = scene.browser.sign_in(&theirs).await;
    assert_eq!(refused, Outcome::refused("oidc-unavailable"));
    let me = client.me().await;
    assert_eq!(scene.provider_emails(&me.id).await, ["theirs@example.com"]);
    scene.end().await;
}

/// Two organizations whose providers give the same address for somebody make two
/// accounts of them: an address a provider gives is its word, and joins nothing.
#[tokio::test]
async fn the_same_address_from_two_providers_is_two_accounts() {
    let fake = FakeProvider::start().await;
    let theirs_fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .trusting_oidc_provider(&theirs_fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .start()
        .await
        .init_basic()
        .await;
    let scene = Scene {
        org_id: org_of(&ts).await,
        browser: Browser::new(&ts, &fake),
        ts,
        fake,
    };
    scene.set_provider().await;
    let (theirs, _) = another_organization(&scene.ts).await;
    let their_provider = stored_provider(&theirs, &theirs_fake.issuer, &theirs);
    store_provider(&scene.ts, &their_provider).await;

    let address = "someone@example.com";
    let ours_me = scene.account_of(Person::new("subject-1", address)).await;
    theirs_fake.sign_in_as(Person::new("subject-1", address));
    let theirs = Browser::new(&scene.ts, &theirs_fake).sign_in(&theirs).await;
    let theirs_me = scene.ts.client_with_token(theirs.token()).me().await;
    assert_ne!(ours_me.id, theirs_me.id, "two accounts");
    for me in [&ours_me, &theirs_me] {
        assert_eq!(scene.provider_emails(&me.id).await, [address]);
    }
    assert_eq!(scene.identities().await, 2);
    scene.end().await;
    theirs_fake.stop();
}

/// An address a provider gave holds no place: its owner registers with it and a
/// password afterwards, and another person the same provider gives it for is another
/// account. The account the password made then refuses whoever comes new with it.
#[tokio::test]
async fn an_address_a_provider_gave_is_still_free_to_register() {
    let scene = Scene::start().await;
    let ts = &scene.ts;
    let address = "owner@example.com";
    let person = |subject: &str| Person::new(subject, address);

    let squatter = scene.account_of(person("subject-squatter")).await;
    let other = Person::new("subject-other", &address.to_uppercase());
    let other = scene.account_of(other).await;
    assert_ne!(squatter.id, other.id, "two accounts of one address");

    let owner = ts.register_and_login("the-owner", address, PASSWORD).await;
    let owner = owner.me().await;
    let verified = format!(
        "UPDATE users SET email_verified_at = created_at WHERE id = '{}'",
        owner.id
    );
    execute(ts, &verified).await;
    assert_ne!(owner.id, squatter.id);
    let login = json!({ "email": address, "password": PASSWORD });
    ts.anonymous()
        .post("/login", &login)
        .await
        .check_no_content();
    let found = ts.app.store().get_user_by_email(address).await;
    let found = found.expect("the address finds its owner");
    assert_eq!(found.id, owner.id, "and nobody else");

    let late = scene.sign_in_as(person("subject-late")).await;
    assert_eq!(late, Outcome::refused("oidc-email-taken"));
    // Those made before stay who they were.
    let again = scene.account_of(person("subject-squatter")).await;
    assert_eq!(again.id, squatter.id);
    // An account that is deleted is nobody's to sign in to and link: its address
    // refuses a newcomer no more (a registration still, as an address once used).
    delete_account(ts, &owner.id).await;
    let late = scene.account_of(person("subject-late")).await;
    assert!(![&squatter.id, &other.id, &owner.id].contains(&&late.id));
    scene.end().await;
}

/// Marks an account deleted.
async fn delete_account(ts: &TestServer, user_id: &str) {
    let now = time_sql(1);
    let deleted = format!("UPDATE users SET deleted_at = {now} WHERE id = '{user_id}'");
    execute(ts, &deleted).await;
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

/// A provider that is given another issuer or client keeps no secret it had: the secret
/// is asked for again, and the sign-ins started through the one before do not come
/// back through the new one.
#[tokio::test]
async fn a_secret_stays_with_its_issuer_and_client() {
    let scene = Scene::without_a_provider().await;
    let first = scene.set_provider().await;
    let started = scene.go_to_provider().await;
    let before = stored(&scene).await.id;

    let refused = scene.put("another-client", json!({})).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_at(), "/clientSecret");
    // Given anew, it is another provider; the sign-in started before ends with the
    // one it was started through.
    let other = scene.put("another-client", json!({ "clientSecret": "s" }));
    let other: OidcProvider = other.await.ok_json();
    assert!(other.has_client_secret && other.created_at >= first.created_at);
    assert_ne!(stored(&scene).await.id, before, "another provider");
    let ended = scene.browser.come_back(&started).await;
    assert_eq!(ended, Outcome::refused("oidc-state-invalid"));
    // Back to the first client, with its secret: the same provider then on.
    scene.set_provider().await;
    let again = stored(&scene).await.id;
    let closed = settings(&scene.fake, Newcomers::Refused);
    let closed = scene.ts.client.put(&scene.path(), &closed).await;
    closed.check_ok();
    assert_eq!(stored(&scene).await.id, again, "the same issuer and client");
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

/// A setting left out of a change of the provider stays as it is, as the secret does:
/// giving a new secret does not open an organization closed to newcomers, nor switch on
/// a provider that is off. A start that names no organization is a bad request.
#[tokio::test]
async fn what_a_change_leaves_out_stays() {
    let scene = Scene::without_a_provider().await;
    let off = json!({ "clientSecret": CLIENT_SECRET, "autoJoin": false, "enabled": false });
    let closed: OidcProvider = scene.put(CLIENT_ID, off).await.ok_json();
    assert!(!closed.auto_join && !closed.enabled);
    let callback = format!("/api/v1/auth/oidc/callback/{}", scene.org_id);
    let redirect_uri = &closed.redirect_uri;
    assert!(redirect_uri.ends_with(&callback), "{redirect_uri}");
    // Another client is another provider; the address to register stays the
    // organization's, and what was left out stays too.
    for (client, secret) in [(CLIENT_ID, "rotated"), ("another-client", "s")] {
        let changed = scene.put(client, json!({ "clientSecret": secret })).await;
        let changed: OidcProvider = changed.ok_json();
        assert!(!changed.auto_join && !changed.enabled, "{changed:?}");
        assert_eq!(&changed.redirect_uri, redirect_uri, "{client}");
    }

    let start = format!("{}/api/v1/auth/oidc/start", scene.ts.base_url);
    let unnamed = reqwest::Client::new().post(start);
    let unnamed = unnamed.header("X-Requested-With", "XMLHttpRequest").send();
    let unnamed = unnamed.await.expect("an answer");
    assert_eq!(unnamed.status(), StatusCode::BAD_REQUEST);
    scene.end().await;
}

/// A subject longer than `OpenID Connect` lets one be (255 bytes), or one with U+0000,
/// which PostgreSQL keeps in no text, is no token of a provider's: refused, and no
/// account made; at the limit, it signs in. An email address longer than an account's may
/// be, or with U+0000, is none: a newcomer with it is refused as one without an address,
/// and somebody known signs in whatever address comes. A name with U+0000 is none, as if
/// the token gave none.
#[tokio::test]
async fn texts_of_a_token_the_store_cannot_keep_are_refused_or_none() {
    let scene = Scene::start().await;
    let users_before = scene.users().await;
    let long_email = format!("{}@example.com", "a".repeat(243));
    for (subject, email, refusal) in [
        (
            &*"s".repeat(256),
            "long-subject@example.com",
            "oidc-token-invalid",
        ),
        ("sub\0ject", "nul-subject@example.com", "oidc-token-invalid"),
        ("subject-long-email", &long_email, "oidc-email-missing"),
        (
            "subject-nul-email",
            "nul\0@example.com",
            "oidc-email-missing",
        ),
    ] {
        let answer = scene.sign_in_as(Person::new(subject, email)).await;
        assert_eq!(answer, Outcome::refused(refusal), "{subject:?} {email:?}");
    }
    assert_eq!(scene.users().await, users_before, "no account made");
    // Known already: a later address too long does not keep them out.
    let at_the_limit = "s".repeat(255);
    for email in ["at-the-limit@example.com", &long_email] {
        scene
            .sign_in_as(Person::new(&at_the_limit, email))
            .await
            .token();
    }

    let mut named = Person::new("subject-nul-name", "nul-name@example.com");
    named.name = Some("Na\0me".to_owned());
    named.given_name = Some("Gi\0ven".to_owned());
    named.family_name = Some("Fa\0mily".to_owned());
    named.preferred_username = Some("pre\0ferred".to_owned());
    let me = scene.account_of(named).await;
    assert_eq!(names_of(&me), ["", "", ""], "no part of the name came");
    assert_eq!(me.username, "nul-name", "the user name is the address's");
    scene.end().await;
}

/// The first, the last and the custom name of an account.
fn names_of(user: &User) -> [&str; 3] {
    let name = &user.name;
    [&name.first_name, &name.last_name, &name.custom_name]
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
