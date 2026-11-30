//! What an organization does with a real provider, from the first setting to a move to
//! another realm, as people and browsers do it: four parts, each with its time, after a
//! part 0 that shows fvoci checks the provider's certificate.
//!
//! 1. The provider is set, and fvoci reads its discovery document over TLS to accept
//!    it (an issuer Keycloak does not serve is refused).
//! 2. The account links the provider with its password, and a new browser signs in
//!    through it: PKCE with S256, a `state` and a `nonce`, the issuer of RFC 9207 in the
//!    answer, the code exchanged and the ID token checked against the provider's keys.
//! 3. The organization stops taking passwords: a session made through the provider
//!    switches that on, and every other is answered `sso_required`.
//! 4. The provider moves to the second realm through pending settings, tried by a
//!    sign-in there that ends the sessions of the first.

use std::time::Instant;

use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};

use super::browser::{Browser, Route, with_parameter};
use super::keycloak::Keycloak;
use super::signin::{self, Landing, Started};
use super::{EMAIL, Trial, Work};
use crate::docker::scenario::text;
use crate::steps::say;

/// The account's login name.
const USERNAME: &str = "sso-admin";

/// The organization's account, signed in with a password, and its organization.
#[derive(Debug)]
pub(super) struct Account {
    /// The browser of the session made with the password.
    browser: Browser,
    org_id: String,
    /// The organization's workspace.
    workspace: String,
    password: String,
}

impl Account {
    /// Registers the account and its organization, and signs in with the password.
    ///
    /// # Errors
    ///
    /// Fails if the server does not take the account in.
    pub(super) fn register(trial: &Trial, work: &Work, route: &Route) -> Result<Self> {
        let browser = Browser::new(work, "password", &trial.base, route)?;
        let password = crate::docker::hex(&crate::docker::random::<16>()?);
        browser
            .api(
                "POST",
                "/api/v1/register",
                Some(&json!({
                    "username": USERNAME,
                    "email": EMAIL,
                    "password": password,
                    "organizationName": "Single sign-on",
                })),
            )?
            .expect_success("the registration")?;
        browser
            .api(
                "POST",
                "/api/v1/login",
                Some(&json!({"username": USERNAME, "password": password})),
            )?
            .expect_success("the login")?;
        let workspaces = browser
            .api("GET", "/api/v1/users/me/workspaces", None)?
            .expect(200, "the workspaces")?
            .json()?;
        let shared = workspaces
            .as_array()
            .into_iter()
            .flatten()
            .find(|workspace| workspace["kind"] == "shared")
            .with_context(|| {
                format!("the account has no workspace of an organization: {workspaces}")
            })?;
        Ok(Self {
            org_id: text(shared, "orgId")?,
            workspace: text(shared, "id")?,
            browser,
            password,
        })
    }

    /// The address the provider sends people back to, which the realms' clients take.
    pub(super) fn redirect_uri(&self, trial: &Trial) -> String {
        format!("{}/api/v1/auth/oidc/callback/{}", trial.base, self.org_id)
    }

    fn provider_path(&self) -> String {
        format!("/api/v1/org/{}/oidc", self.org_id)
    }

    /// A route of what is the organization's, to see whether it is closed to a session.
    fn closed_route(&self) -> String {
        format!("/api/v1/w/{}/favorites", self.workspace)
    }
}

/// What the journey has to go on.
#[derive(Debug)]
pub(super) struct Rig<'a> {
    pub(super) trial: &'a Trial,
    pub(super) work: &'a Work,
    pub(super) route: &'a Route,
    pub(super) keycloak: &'a Keycloak<'a>,
    pub(super) account: &'a Account,
}

impl Rig<'_> {
    fn browser(&self, name: &str) -> Result<Browser> {
        Browser::new(self.work, name, &self.trial.base, self.route)
    }

    fn redirect_uri(&self) -> String {
        self.account.redirect_uri(self.trial)
    }

    /// The setting of a provider: its issuer in the realm, and the client's secret.
    fn settings(&self, realm: &super::Realm) -> Value {
        json!({
            "issuer": self.keycloak.issuer(realm),
            "clientId": realm.client_id,
            "clientSecret": realm.client_secret,
        })
    }

    /// Starts a sign-in of `browser` through the organization's provider.
    fn start(&self, browser: &Browser, body: Option<&Value>) -> Result<Started> {
        let path = format!("/api/v1/auth/oidc/start?org={}", self.account.org_id);
        Started::of(
            &browser
                .api("POST", &path, body)?
                .expect(200, "the start of a sign-in")?,
        )
    }

    /// Takes `started` through the provider's pages as the person of `realm`, checks
    /// what the request and the provider's answer carry, and brings the browser back to
    /// fvoci. Returns the address the provider sent it to, and where fvoci sent it.
    fn through(
        &self,
        browser: &Browser,
        started: &Started,
        realm: &super::Realm,
    ) -> Result<(String, Landing)> {
        started.check(self.keycloak, realm, &self.redirect_uri())?;
        let callback = signin::at_provider(browser, &started.authorization_url, realm)?;
        signin::check_coming_back(
            &callback,
            started,
            &self.keycloak.issuer(realm),
            &self.redirect_uri(),
        )?;
        let landing = Landing::of(&browser.get(&callback)?)?;
        Ok((callback, landing))
    }

    /// A browser that signed in through `realm`, with a session of it.
    fn signed_in(&self, name: &str, realm: &super::Realm) -> Result<Browser> {
        let browser = self.browser(name)?;
        let started = self.start(&browser, None)?;
        self.through(&browser, &started, realm)?.1.succeeded()?;
        Ok(browser)
    }

    /// The provider of the organization, as `browser` reads it.
    fn provider_of(&self, browser: &Browser) -> Result<Value> {
        browser
            .api("GET", &self.account.provider_path(), None)?
            .expect(200, "reading the provider")?
            .json()
    }

    /// The account of a browser's session, by its login name.
    fn who(browser: &Browser) -> Result<String> {
        let me = browser
            .api("GET", "/api/v1/users/me", None)?
            .expect(200, "the account of the session")?
            .json()?;
        text(&me, "username")
    }
}

/// Part 0, before the authority is trusted: fvoci checks the provider's certificate, so
/// the provider is refused as one that cannot be verified. Nothing of the setting is kept.
///
/// # Errors
///
/// Fails if fvoci takes the provider without trusting the authority that signed it.
pub(super) fn untrusted(rig: &Rig<'_>) -> Result<()> {
    timed("0 the provider is refused without the authority", || {
        let account = rig.account;
        account
            .browser
            .api(
                "PUT",
                &account.provider_path(),
                Some(&rig.settings(rig.trial.oidc.first())),
            )?
            .expect_problem(
                400,
                "oidc_issuer_unverified",
                "a provider with an unknown authority",
            )?;
        account
            .browser
            .api("GET", &account.provider_path(), None)?
            .expect(404, "the provider that was refused")?;
        Ok(())
    })
}

/// Runs the four parts, saying how long each took.
///
/// # Errors
///
/// Fails at the first thing that is not as a real provider makes it.
pub(super) fn run(rig: &Rig<'_>) -> Result<()> {
    timed("1 provider set and tried over TLS", || connect(rig))?;
    let sso = timed("2 link, PKCE sign-in, state, nonce, iss", || sign_in(rig))?;
    timed("3 sso_required wall", || require_sso(rig, &sso))?;
    timed("4 pending provider move to the second realm", || {
        move_provider(rig, &sso)
    })
}

fn timed<T>(part: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let started = Instant::now();
    let value = work().with_context(|| format!("part {part}"))?;
    say(&format!(
        "    [{part}] passed in {:.1}s",
        started.elapsed().as_secs_f64()
    ));
    Ok(value)
}

/// Part 1: the first realm is set; what Keycloak does not serve is refused; the login
/// page offers the provider.
fn connect(rig: &Rig<'_>) -> Result<()> {
    let account = rig.account;
    let first = rig.trial.oidc.first();
    let path = account.provider_path();
    let missing = json!({
        "issuer": format!("{}/realms/no-such-realm", rig.keycloak.origin()),
        "clientId": first.client_id,
        "clientSecret": first.client_secret,
    });
    account
        .browser
        .api("PUT", &path, Some(&missing))?
        .expect_problem(
            400,
            "oidc_issuer_unverified",
            "a realm keycloak does not serve",
        )?;
    let provider = account
        .browser
        .api("PUT", &path, Some(&rig.settings(first)))?
        .expect(200, "setting the provider")?;
    ensure!(
        !provider.body.contains(&first.client_secret),
        "the provider's answer holds the client secret"
    );
    let provider = provider.json()?;
    ensure!(
        provider["issuer"] == rig.keycloak.issuer(first).as_str()
            && provider["clientId"] == first.client_id
            && provider["hasClientSecret"] == true
            && provider["enabled"] == true
            && provider["ssoRequired"] == false,
        "the provider is not as it was set: {provider}"
    );
    ensure!(
        provider["redirectUri"] == rig.redirect_uri().as_str(),
        "the address to register with Keycloak is {}, not {}",
        provider["redirectUri"],
        rig.redirect_uri()
    );
    let options = rig
        .browser("anonymous")?
        .api(
            "GET",
            &format!("/api/v1/login-options?org={}", account.org_id),
            None,
        )?
        .expect(200, "the login page's options")?
        .json()?;
    ensure!(
        options["organization"]["oidc"] == true,
        "the login page does not offer the provider: {options}"
    );
    Ok(())
}

/// Part 2: the account links the provider, a new browser signs in as that account, and
/// what is forged or repeated does not.
fn sign_in(rig: &Rig<'_>) -> Result<Browser> {
    let account = rig.account;
    let first = rig.trial.oidc.first();
    // Linking: the person gives the account's password, and the provider vouches for
    // the account's own address. It signs nobody in.
    let started = rig.start(
        &account.browser,
        Some(&json!({"linkPassword": account.password})),
    )?;
    let (_, landing) = rig.through(&account.browser, &started, first)?;
    ensure!(
        super::browser::parameter(&landing.location, "oidc_linked").as_deref() == Some("1"),
        "the link did not end in oidc_linked=1: {}",
        landing.location
    );
    // A new browser, with no session, signs in through the provider.
    let sso = rig.browser("sso")?;
    let started = rig.start(&sso, None)?;
    let (callback, landing) = rig.through(&sso, &started, first)?;
    landing.succeeded()?;
    ensure!(
        Rig::who(&sso)? == USERNAME,
        "the provider's sign-in is not in the account that linked it"
    );
    ensure!(
        rig.provider_of(&sso)?["canRequireSso"] == true
            && rig.provider_of(&account.browser)?["canRequireSso"] == false,
        "only the session made through the provider proves that it lets people in"
    );
    // The same answer of the provider is no sign-in a second time.
    let again = Landing::of(&sso.get(&callback)?)?;
    ensure!(
        again.error().is_some(),
        "an answer that was used signed in again"
    );
    ensure!(
        Rig::who(&sso)? == USERNAME,
        "the repeated answer ended the session"
    );
    // An answer that names another issuer (RFC 9207) is refused before its code is used.
    let forged = rig.browser("forged-issuer")?;
    let started = rig.start(&forged, None)?;
    let callback = signin::at_provider(&forged, &started.authorization_url, first)?;
    let landing =
        Landing::of(&forged.get(&with_parameter(&callback, "iss", "https://evil.example"))?)?;
    ensure!(
        landing.error().is_some(),
        "an answer of another issuer signed in"
    );
    forged
        .api("GET", "/api/v1/users/me", None)?
        .expect(401, "the account of a refused sign-in")?;
    Ok(sso)
}

/// Part 3: the organization takes no password from the next request; the session of the
/// provider goes on, the others are told so.
fn require_sso(rig: &Rig<'_>, sso: &Browser) -> Result<()> {
    let account = rig.account;
    let first = rig.trial.oidc.first();
    let path = account.provider_path();
    let wall = account.closed_route();
    let switch_on = json!({
        "issuer": rig.keycloak.issuer(first),
        "clientId": first.client_id,
        "ssoRequired": true,
    });
    account
        .browser
        .api("PUT", &path, Some(&switch_on))?
        .expect_problem(
            409,
            "sso_unproven",
            "a password session switching single sign-on on",
        )?;
    let provider = sso
        .api("PUT", &path, Some(&switch_on))?
        .expect(200, "the provider's session switching single sign-on on")?
        .json()?;
    ensure!(
        provider["ssoRequired"] == true,
        "single sign-on is not on: {provider}"
    );
    for route in [&wall, &path] {
        account.browser.api("GET", route, None)?.expect_problem(
            401,
            "sso_required",
            "the password session",
        )?;
    }
    let fresh = rig.browser("password-again")?;
    fresh
        .api(
            "POST",
            "/api/v1/login",
            Some(&json!({"username": USERNAME, "password": account.password})),
        )?
        .expect_success("a new login with the password")?;
    fresh
        .api("GET", &wall, None)?
        .expect_problem(401, "sso_required", "a new password session")?;
    let listed = fresh
        .api("GET", "/api/v1/users/me/workspaces", None)?
        .expect(200, "the workspaces of a password session")?
        .json()?;
    ensure!(
        listed.to_string().contains("\"ssoRequired\":true"),
        "the workspaces do not say the organization is closed: {listed}"
    );
    sso.api("GET", &wall, None)?
        .expect(200, "the provider's session")?;
    sso.api("GET", &path, None)?
        .expect(200, "the provider's session reading its provider")?;
    // The session stays and opens what is of no organization that takes no password.
    account
        .browser
        .api("GET", "/api/v1/users/me", None)?
        .expect(200, "the password session's own account")?;
    Ok(())
}

/// Part 4: the second realm is saved aside while the organization takes no password,
/// tried by a sign-in, and put in use; the sessions of the first realm end.
fn move_provider(rig: &Rig<'_>, old: &Browser) -> Result<()> {
    let account = rig.account;
    let (first, second) = (rig.trial.oidc.first(), rig.trial.oidc.second());
    let path = account.provider_path();
    // The trial ties the new identity to the account only from a session made through
    // the provider a few minutes ago: make one now.
    let recent = rig.signed_in("recent", first)?;
    let saved = recent
        .api("PUT", &path, Some(&rig.settings(second)))?
        .expect(200, "saving the second realm")?;
    ensure!(
        !saved.body.contains(&second.client_secret),
        "the pending settings' answer holds the client secret"
    );
    let saved = saved.json()?;
    ensure!(
        saved["issuer"] == rig.keycloak.issuer(first).as_str()
            && saved["pending"]["issuer"] == rig.keycloak.issuer(second).as_str()
            && saved["pending"]["clientId"] == second.client_id
            && saved["pending"]["hasClientSecret"] == true
            && !saved["pending"]["bindsIdentityUntil"].is_null(),
        "the second realm is not saved aside as pending: {saved}"
    );
    // Nobody is moved yet: a sign-in still goes to the first realm.
    let unmoved = rig.start(&rig.browser("unmoved")?, None)?;
    unmoved.check(rig.keycloak, first, &rig.redirect_uri())?;

    let trial_path = format!("{path}/pending/sign-in");
    let started = Started::of(
        &recent
            .api("POST", &trial_path, None)?
            .expect(200, "the trial")?,
    )?;
    let (_, landing) = rig.through(&recent, &started, second)?;
    let landing = landing.succeeded()?;
    ensure!(
        super::browser::parameter(&landing.location, "oidc_pending").as_deref() == Some("applied")
            && landing
                .location
                .contains(&format!("/org/{}", account.org_id)),
        "the trial did not put the settings in use: {}",
        landing.location
    );
    let moved = rig.provider_of(&recent)?;
    ensure!(
        moved["issuer"] == rig.keycloak.issuer(second).as_str()
            && moved["clientId"] == second.client_id
            && moved["pending"].is_null()
            && moved["former"]["issuer"] == rig.keycloak.issuer(first).as_str()
            && moved["ssoRequired"] == true
            && moved["canRequireSso"] == true,
        "the provider did not move to the second realm: {moved}"
    );
    // The sessions made through the first realm are over; the password session stays,
    // and stays closed out of the organization.
    old.api("GET", "/api/v1/users/me", None)?
        .expect(401, "a session of the first realm after the move")?;
    account
        .browser
        .api("GET", &account.closed_route(), None)?
        .expect_problem(401, "sso_required", "the password session after the move")?;
    // People sign in through the second realm now, to the same account.
    let after = rig.start(&rig.browser("after")?, None)?;
    after.check(rig.keycloak, second, &rig.redirect_uri())?;
    let newcomer = rig.signed_in("second-realm", second)?;
    ensure!(
        Rig::who(&newcomer)? == USERNAME,
        "the second realm's sign-in is not in the account"
    );
    newcomer
        .api("GET", &account.closed_route(), None)?
        .expect(200, "a session of the second realm")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_that_fails_says_which_one() {
        let error = timed("2 something", || -> Result<()> { anyhow::bail!("broken") })
            .expect_err("the part fails");
        assert!(
            format!("{error:#}").contains("part 2 something: broken"),
            "{error:#}"
        );
        assert_eq!(timed("1", || Ok(7)).expect("a part that passes"), 7);
    }
}
