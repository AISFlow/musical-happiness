//! What an organization does with a real provider, from the first setting to a move to
//! another realm, as people and browsers do it: four parts, each with its time, after a
//! part 0 that shows fvoci checks the provider's certificate.
//!
//! 1. The provider is set, and fvoci reads its discovery document over TLS to accept
//!    it (an issuer Keycloak does not serve is refused).
//! 2. The account links the provider with its password, and a new browser signs in
//!    through it: PKCE with S256, a `state` and a `nonce`, the issuer of RFC 9207 in the
//!    answer, the code exchanged and the ID token checked against the provider's keys.
//!    The answer is then repeated from a copy of the browser that still holds the
//!    sign-in's cookie, and three others are changed (another issuer, no issuer,
//!    another `state`): each is refused as `oidc-state-invalid`, and signs nobody in.
//! 3. The organization stops taking passwords: a session made through the provider
//!    switches that on, and every other is answered `sso_required`.
//! 4. The provider moves to the second realm through pending settings, tried by a
//!    sign-in there that ends the sessions of the first.

mod parts;

use std::cell::RefCell;
use std::time::Instant;

use anyhow::{Context as _, Result};
use serde_json::{Value, json};

use super::browser::{Browser, Route};
use super::keycloak::Keycloak;
use super::signin::{self, Distinct, Landing, Started};
use super::{EMAIL, Trial, Work};
use crate::docker::scenario::text;
use crate::steps::say;

use self::parts::{connect, move_provider, require_sso, sign_in};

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
                Some(&json!({"email": EMAIL, "password": password})),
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

    /// The password of the account: a secret that must be found nowhere in the installation.
    pub(super) fn password(&self) -> &str {
        &self.password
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
    trial: &'a Trial,
    work: &'a Work,
    route: &'a Route,
    keycloak: &'a Keycloak<'a>,
    account: &'a Account,
    /// The `state` and `nonce` of the sign-ins started so far.
    distinct: RefCell<Distinct>,
}

impl<'a> Rig<'a> {
    pub(super) fn new(
        trial: &'a Trial,
        work: &'a Work,
        route: &'a Route,
        keycloak: &'a Keycloak<'a>,
        account: &'a Account,
    ) -> Self {
        Self {
            trial,
            work,
            route,
            keycloak,
            account,
            distinct: RefCell::default(),
        }
    }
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
        self.remember(Started::of(
            &browser
                .api("POST", &path, body)?
                .expect(200, "the start of a sign-in")?,
        )?)
    }

    /// Takes note of the `state` and `nonce` of a sign-in that was started: each is its
    /// own, and none was in an earlier request.
    fn remember(&self, started: Started) -> Result<Started> {
        self.distinct.borrow_mut().note(&started)?;
        Ok(started)
    }

    /// Checks the authorization request of `started` against the realm's issuer, client
    /// and the address fvoci sends people back to.
    fn check_request(&self, started: &Started, realm: &super::Realm) -> Result<()> {
        started.check(
            &self.keycloak.issuer(realm),
            realm.client_id,
            &self.redirect_uri(),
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
        self.check_request(started, realm)?;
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
