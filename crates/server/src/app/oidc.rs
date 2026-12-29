//! Signing in through an organization's `OpenID Connect` provider: the provider as its
//! administrators set it, what a login page shows, and a sign-in from its start to
//! the session.
//!
//! While the organization keeps the provider it moved away from, somebody the provider
//! vouches for who has no account is asked whether they had one before any is made
//! (`oidc_carry.rs`). The account of a first sign-in is made in `oidc_account.rs`.
//!
//! A person is known by the issuer of the provider and the subject it gives them. An
//! account is never found by its email address: a person who signs in for the first
//! time gets an account of their own, and if their address is another account's the
//! sign-in is refused rather than joined to it.

mod callback;

use std::net::IpAddr;
use std::time::Instant;

use fvoci_store::{Applied, FlowPurpose, LoginFlow, OidcRefusal, PendingProvider, StoredProvider};

use super::App;
pub(super) use super::oidc_account::logged;
use super::oidc_purpose::Purpose as _;
use crate::auth::limiter::RetryAfter;
use crate::auth::now_millis;
use crate::auth::oidc::provider::{self, ProviderError};
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, Reason};

/// The path, under the server's address, below which a provider sends a browser back:
/// each organization has an address of its own there, `…/callback/{orgId}`.
pub const CALLBACK_PATH: &str = "/api/v1/auth/oidc/callback";

/// How long a sign-in may take from its start to its return, in milliseconds.
pub const LOGIN_FLOW_LIFETIME_MILLIS: i64 = 10 * 60 * 1000;

/// The scopes a sign-in asks for: the ID token, with the email address and the name.
const SCOPES: &str = "openid email profile";

/// The target of this module's log events. An event written in a module below names it,
/// and so is logged under this module, as one written here is.
const LOG_TARGET: &str = module_path!();

/// Why a sign-in through a provider did not end in a session: what the login page is
/// told, by the name of the problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginFailure {
    /// The reason, one of the `Oidc…` ones.
    Reason(Reason),
}

impl LoginFailure {
    /// The name the login page gets in its `oidc_error` parameter.
    pub fn name(self) -> String {
        match self {
            Self::Reason(reason) => reason.name(),
        }
    }
}

impl From<Reason> for LoginFailure {
    fn from(reason: Reason) -> Self {
        Self::Reason(reason)
    }
}

/// What came of a sign-in that came back from a provider, and where the browser goes
/// to be told.
#[derive(Debug)]
pub struct Returned {
    /// The organization of the sign-in, where there is one.
    pub org_id: Option<String>,
    /// The page that tells a failure.
    pub back_to: BackTo,
    /// How it ended.
    pub result: Result<FinishedLogin, LoginFailure>,
}

/// The page a sign-in that came back goes on to with a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackTo {
    /// The login page of the organization.
    LoginPage,
    /// The organization's page: a trial of its pending settings was started there by
    /// an administrator who is signed in.
    Organization,
}

/// A sign-in that was started: where the browser goes, and the secret its cookie keeps
/// so that only this browser can finish it.
#[derive(Clone)]
pub struct StartedLogin {
    /// The provider's address to send the browser to.
    pub authorization_url: String,
    /// The secret for the browser's cookie.
    pub browser_secret: String,
}

impl std::fmt::Debug for StartedLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartedLogin").finish_non_exhaustive()
    }
}

/// What a browser brings back from the provider.
#[derive(Clone, Default)]
pub struct Callback {
    /// The `state` parameter.
    pub state: String,
    /// The `code` parameter.
    pub code: String,
    /// The `error` parameter: the provider did not let the person sign in.
    pub error: Option<String>,
    /// The secret of the browser's cookie.
    pub browser_secret: String,
    /// The organization the address it came back to names: each organization has an
    /// address of its own (`…/callback/{orgId}`).
    pub org_id: String,
    /// The `iss` parameter (RFC 9207): the issuer that answered, if it says.
    pub issuer: Option<String>,
    /// The token of the session cookie the browser came back with, if it has one: a
    /// sign-in that links ends only for the session it was started from.
    pub session_token: Option<String>,
    /// The secret of the cookie of the sign-in held for this browser, if it has one:
    /// a sign-in that carries over ends only for the browser it is held for.
    pub held_secret: Option<String>,
    /// The request's `Accept-Language`: what an account that comes into the
    /// organization by the sign-in has its welcome board written by, where its
    /// settings name no language.
    pub accept_language: Option<String>,
}

impl std::fmt::Debug for Callback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Callback")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// How a sign-in through a provider ended where it is stored.
#[derive(Debug)]
pub(super) struct Ended {
    /// What a trial of the pending settings did; `None` for any other sign-in.
    pub(super) applied: Option<Applied>,
    /// Whether the account came into the organization by it, as a member.
    pub(super) joined: bool,
}

/// How a sign-in through a provider ended well.
#[derive(Clone)]
pub enum FinishedLogin {
    /// In a session.
    SignedIn {
        /// The token of the new session.
        token: String,
    },
    /// In an identity tied to the account of the session it was started from: no
    /// session is made, and the one there goes on.
    Linked,
    /// In a session made through the pending settings, which are the provider's now.
    Applied {
        /// The token of the new session.
        token: String,
    },
    /// In no session yet: the provider vouches for somebody without an account while
    /// the organization keeps its former provider, and what it said is held until
    /// they say whether they had an account (`oidc_carry.rs`).
    Held {
        /// The secret for the browser's cookie of the held sign-in.
        secret: String,
    },
}

impl std::fmt::Debug for FinishedLogin {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SignedIn { .. } => "SignedIn",
            Self::Linked => "Linked",
            Self::Applied { .. } => "Applied",
            Self::Held { .. } => "Held",
        })
    }
}

impl App {
    /// The address the provider of the organization `org_id` sends a browser back to:
    /// from the server's own address (`server_url`), never from what a request says its
    /// host is. Each organization has its own, so that what one organization's provider
    /// sends back is never taken for another's (a mix-up of providers); it is known
    /// before the provider is set, and stays when the provider is changed.
    pub fn oidc_redirect_uri(&self, org_id: &str) -> String {
        self.settings()
            .server_url()
            .at(&format!("{CALLBACK_PATH}/{org_id}"))
    }

    /// Starts a sign-in through the provider of the organization `org_id`: stores what
    /// the browser must bring back, and says where to send the browser.
    ///
    /// # Errors
    ///
    /// Returns 409 with [`Reason::OidcUnavailable`] if the organization has no provider
    /// that is on or it cannot be reached, and 429 for too many sign-ins from `address`.
    pub async fn start_oidc_login(
        &self,
        org_id: &str,
        address: Option<IpAddr>,
    ) -> Result<StartedLogin, AppError> {
        self.start_oidc_flow(org_id, address, FlowPurpose::SignIn)
            .await
    }

    /// Starts a sign-in as [`Self::start_oidc_login`] does, for `purpose`: to sign in,
    /// to link (`App::start_oidc_link`), to try the pending settings
    /// (`App::start_oidc_trial`), or to carry a held sign-in over
    /// (`App::start_oidc_carry_over`). A trial's `pending_at` is the time of the
    /// settings pending when it starts, whatever it was asked with.
    pub(super) async fn start_oidc_flow(
        &self,
        org_id: &str,
        address: Option<IpAddr>,
        mut purpose: FlowPurpose,
    ) -> Result<StartedLogin, AppError> {
        // Counted against the address as a login is, and let go at once: the requests
        // to the provider below are no password work, and must not keep the address's
        // other logins waiting.
        drop(
            self.login_limiter()
                .admit_registration(address, Instant::now())
                .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?,
        );
        // What is in the way is the provider's (409); the store's failures are the
        // server's own (500).
        let unavailable = || {
            AppError::conflict("no sign-in through the organization's provider can start now")
                .with_reason(Reason::OidcUnavailable)
        };
        if !self
            .is_open_to_flow(org_id, &purpose)
            .await
            .map_err(|error| AppError::from(error).context("reading the organization"))?
        {
            return Err(purpose.nothing_to_start());
        }
        let org = self
            .enter_org_for_sign_in(org_id)
            .ok_or_else(|| purpose.nothing_to_start())?;
        let stored = org
            .provider_to_start(&mut purpose)
            .await
            .map_err(|error| AppError::from(error).context("reading the provider"))?
            .ok_or_else(|| purpose.nothing_to_start())?;
        let discovery = provider::discover(self.oidc_fetcher(), &stored.issuer)
            .await
            .map_err(|error| {
                provider_failure(&error, Reason::OidcUnavailable);
                unavailable()
            })?;

        let (state, nonce, verifier, browser_secret) =
            (new_secret(), new_secret(), new_secret(), new_secret());
        // The address first: a provider whose address is none starts nothing.
        let mut url = reqwest::Url::parse(&discovery.authorization_endpoint).map_err(|_| {
            tracing::warn!(
                org_id,
                "the authorization endpoint of a provider is no address"
            );
            unavailable()
        })?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &stored.client_id)
            .append_pair("redirect_uri", &self.oidc_redirect_uri(org_id))
            .append_pair("scope", SCOPES)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &pkce_challenge(&verifier))
            .append_pair("code_challenge_method", "S256");

        let now = now_millis();
        if let Err(error) = self.store().delete_ended_oidc_login_flows(now).await {
            tracing::warn!(%error, "unable to remove the sign-ins that ended");
        }
        org.store()
            .create_oidc_login_flow(&LoginFlow {
                state_hash: token_digest(&state),
                browser_hash: token_digest(&browser_secret),
                nonce: nonce.clone(),
                pkce_verifier: verifier.clone(),
                org_id: org_id.to_owned(),
                provider_id: stored.id.clone(),
                created_at: now,
                expires_at: now.saturating_add(LOGIN_FLOW_LIFETIME_MILLIS),
                purpose: purpose.clone(),
            })
            .await
            .map_err(|error| {
                // What it was to go through went a moment ago: the pending settings,
                // the held sign-in, or the provider itself.
                if error.is_not_found() {
                    purpose.nothing_to_start()
                } else {
                    AppError::from(error).context("storing a sign-in")
                }
            })?;
        Ok(StartedLogin {
            authorization_url: url.into(),
            browser_secret,
        })
    }
}

/// How a sign-in that ends in a session is stored.
#[derive(Debug, Clone, Copy)]
pub(super) enum Ending<'a> {
    /// Through the provider as it is.
    SignIn,
    /// Through the pending settings, which become the provider's, in the account of
    /// the administrator who tries them only.
    Trial(TrialEnd<'a>),
}

/// The end of a trial of the pending settings, as the sign-in that came back names it.
#[derive(Clone, Copy)]
pub(super) struct TrialEnd<'a> {
    /// When the pending settings were saved.
    pub(super) pending_at: i64,
    /// The administrator who started it.
    pub(super) trier_id: &'a str,
    /// The session it was started from; empty for none.
    pub(super) session_id: &'a str,
    /// The token of the session cookie the browser came back with, if it has one.
    pub(super) came_with: Option<&'a str>,
}

impl std::fmt::Debug for TrialEnd<'_> {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrialEnd")
            .field("pending_at", &self.pending_at)
            .field("trier_id", &self.trier_id)
            .finish_non_exhaustive()
    }
}

/// The provider as a trial signs in through it: with the pending settings' issuer,
/// client and secret, if they are of this very provider.
pub(super) fn trying(stored: &StoredProvider, pending: &PendingProvider) -> Option<StoredProvider> {
    (pending.provider_id == stored.id).then(|| pending.applied_to(stored))
}

/// The failure of a sign-in that the store refused at its end, logged.
pub(super) fn refused(refusal: OidcRefusal, stored: &StoredProvider) -> LoginFailure {
    match refusal {
        OidcRefusal::ProviderGone => {
            tracing::info!(org_id = %stored.org_id, "the provider was switched off or changed while a sign-in through it was under way");
            Reason::OidcUnavailable.into()
        }
        OidcRefusal::JoinClosed => Reason::OidcJoinClosed.into(),
        OidcRefusal::NotTheTrier => {
            tracing::info!(org_id = %stored.org_id, "a trial of pending settings vouched for somebody who is not its administrator, or who administers the organization no more");
            Reason::OidcTrialAccount.into()
        }
        OidcRefusal::NotFresh => {
            tracing::info!(org_id = %stored.org_id, "a trial of pending settings vouched for an identity tied to no account, from a session that does not show a sign-in through the provider just now");
            Reason::OidcTrialStale.into()
        }
        OidcRefusal::AccountChanged => {
            tracing::info!(org_id = %stored.org_id, "an account was deleted, given a password or unlinked from the identity while signing in through a provider");
            Reason::OidcUnavailable.into()
        }
    }
}

/// The PKCE challenge of a verifier: its SHA-256 in unpadded base64url (S256).
fn pkce_challenge(verifier: &str) -> String {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The failure of a sign-in that the provider's answer is to blame for, logged in the
/// server's words.
fn provider_failure(error: &ProviderError, reason: Reason) -> LoginFailure {
    tracing::info!(%error, "a provider's answer was not taken");
    reason.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pkce_challenge_is_the_s256_of_the_verifier() {
        // RFC 7636, appendix B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    /// The modules whose log events are written in a module below them, each with that
    /// module, from the directory of this crate. The logs are searched by the target of
    /// an event, which is the path of the module it is written in unless it names one:
    /// an event below that named none would be logged under the module below, and a
    /// search for the module above would miss it.
    const EVENTS_BELOW: [(&str, &str); 9] = [
        ("src/app/oidc.rs", "src/app/oidc/callback.rs"),
        ("src/app/invitations.rs", "src/app/invitations/accepting.rs"),
        ("src/app/blocks.rs", "src/app/blocks/writes.rs"),
        ("src/collab/place.rs", "src/collab/place/asking.rs"),
        ("src/collab/worker.rs", "src/collab/worker/task.rs"),
        ("src/api/wikis.rs", "src/api/wikis/import.rs"),
        ("src/api/wikis.rs", "src/api/wikis/trash.rs"),
        ("../store/src/lib.rs", "../store/src/reach.rs"),
        (
            "../store/src/board_automations/due.rs",
            "../store/src/board_automations/due/settling.rs",
        ),
    ];

    /// The events of `tracing`, by their levels.
    const LEVELS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

    /// Read of the sources, as the events of most of them are written with a database, a
    /// document or a worker at hand. Every word of `tracing` in a module below is an event that
    /// names the target first, and the target is the one of the module above: a span, an
    /// attribute or an import of an event's name is refused with an event that names
    /// none. A module that is split after these is not in the list until it is put there.
    #[test]
    fn an_event_written_below_a_module_is_logged_under_it() {
        assert_eq!(LOG_TARGET, "fvoci_server::app::oidc");
        let read = |file: &str| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
            std::fs::read_to_string(path).expect("the source is read")
        };
        for (above, below) in EVENTS_BELOW {
            assert!(
                read(above).contains("\nconst LOG_TARGET: &str = module_path!();\n"),
                "{above} names its own path as the target of its events"
            );
            let source = read(below);
            let words: Vec<usize> = source
                .match_indices("tracing::")
                .map(|(at, _)| at)
                .collect();
            assert!(!words.is_empty(), "{below} writes events");
            assert!(
                !source.contains("LOG_TARGET: "),
                "{below} takes the target of {above}, and keeps none of its own"
            );
            for at in words {
                let named = source[at + "tracing::".len()..]
                    .split_once("!(")
                    .filter(|(level, _)| LEVELS.contains(level))
                    .is_some_and(|(_, said)| said.trim_start().starts_with("target: LOG_TARGET,"));
                assert!(
                    named,
                    "{below}:{}: not an event that names the target of {above}",
                    source[..at].matches('\n').count() + 1
                );
            }
        }
    }
}
