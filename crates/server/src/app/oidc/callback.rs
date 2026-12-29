//! The way back from the provider: the flow taken, the code exchanged and its claims
//! checked, and the account they name let in.

use fvoci_model::{Session, is_email_valid, new_id};
use fvoci_store::{
    Applied, Identity, LoginFlow, OidcAccount, OidcRefusal, StoreError, StoredProvider, TiedTo,
    Tried,
};

use super::super::App;
use super::super::oidc_account::{FoundAccount, Newcomer, proved_address};
use super::super::oidc_purpose::Purpose as _;
use super::super::oidc_settings::secret_context;
use super::{
    BackTo, Callback, Ended, Ending, FinishedLogin, LOG_TARGET, LoginFailure, Returned, logged,
    provider_failure, refused,
};
use crate::auth::now_millis;
use crate::auth::oidc::provider::{self, Client, Discovery, Expected, Grant, IdClaims};
use crate::auth::secret::token_digest;
use crate::error::Reason;

impl App {
    /// Finishes a sign-in that comes back from a provider: takes the sign-in it is,
    /// once, checks that this browser started it, exchanges the code, checks the ID
    /// token, finds or makes the account, and opens a session made through the
    /// provider. Returns the organization of the sign-in with the result: the login
    /// page of a failure is that organization's. Not counted against the address: only
    /// a sign-in that was started comes back, and the start is counted.
    pub async fn finish_oidc_login(&self, callback: &Callback, user_agent: &str) -> Returned {
        let flow = match self.take_flow(callback).await {
            Ok(flow) => flow,
            Err((org_id, failure)) => {
                return Returned {
                    org_id,
                    back_to: BackTo::LoginPage,
                    result: Err(failure),
                };
            }
        };
        let result = self.finish_flow(&flow, callback, user_agent).await;
        if let Err(failure) = &result {
            tracing::info!(target: LOG_TARGET, org_id = %flow.org_id, failure = %failure.name(), "a sign-in through a provider failed");
            if let Some(held_hash) = flow.purpose.held_hash() {
                self.drop_held(&flow.org_id, held_hash).await;
            }
        }
        Returned {
            back_to: flow.purpose.back_to(),
            org_id: Some(flow.org_id),
            result,
        }
    }

    /// The sign-in a callback is for, taken so that it is not taken again, if this
    /// browser started it and it has not ended. Another browser takes nothing: one who
    /// learned the `state` cannot end the sign-in of the browser that started it. A
    /// refusal names the organization of the sign-in, where there is one, for the login
    /// page to go back to.
    async fn take_flow(
        &self,
        callback: &Callback,
    ) -> Result<LoginFlow, (Option<String>, LoginFailure)> {
        let invalid = LoginFailure::Reason(Reason::OidcStateInvalid);
        if callback.state.is_empty() || callback.browser_secret.is_empty() {
            return Err((None, invalid));
        }
        let state_hash = token_digest(&callback.state);
        let taken = self
            .store()
            .take_oidc_login_flow(&state_hash, &token_digest(&callback.browser_secret))
            .await
            .map_err(|error| (None, logged(&error, "taking a sign-in")))?;
        if let Some(flow) = taken {
            if flow.expires_at <= now_millis() {
                return Err((Some(flow.org_id), invalid));
            }
            return Ok(flow);
        }
        let org_id = self
            .store()
            .oidc_login_flow_org(&state_hash)
            .await
            .map_err(|error| (None, logged(&error, "reading a sign-in")))?;
        if let Some(org_id) = &org_id {
            tracing::info!(target: LOG_TARGET, org_id = %org_id, "a sign-in came back to another browser than the one that started it");
        }
        Err((org_id, invalid))
    }

    async fn finish_flow(
        &self,
        flow: &LoginFlow,
        callback: &Callback,
        user_agent: &str,
    ) -> Result<FinishedLogin, LoginFailure> {
        came_back_with_a_code(flow, callback)?;
        let unavailable = LoginFailure::Reason(Reason::OidcUnavailable);
        if !self
            .is_open_to_flow(&flow.org_id, &flow.purpose)
            .await
            .map_err(|error| logged(&error, "reading the organization"))?
        {
            return Err(unavailable);
        }
        let org = self
            .enter_org_for_sign_in(&flow.org_id)
            .ok_or(unavailable)?;
        let stored = org
            .provider_for(flow)
            .await?
            .ok_or_else(|| flow.purpose.gone())?;
        let secret = self.open_client_secret(&stored)?;
        let discovery = provider::discover(self.oidc_fetcher(), &stored.issuer)
            .await
            .map_err(|error| provider_failure(&error, Reason::OidcUnavailable))?;
        // RFC 9207: the issuer that answered, where it says, is the one asked; a
        // provider that says it always says must have.
        let answered_by_it = match &callback.issuer {
            Some(issuer) => *issuer == stored.issuer,
            None => !discovery.authorization_response_iss_parameter_supported,
        };
        if !answered_by_it {
            tracing::info!(target: LOG_TARGET, org_id = %flow.org_id, "a sign-in came back with another issuer than its provider's");
            return Err(Reason::OidcStateInvalid.into());
        }
        // A link that comes back without a session ends here, before the provider is
        // asked for anything: which session it is, is asked where the link is stored.
        if flow.purpose.needs_session() && callback.session_token.is_none() {
            tracing::info!(target: LOG_TARGET, org_id = %flow.org_id, "a sign-in to link came back without a session");
            return Err(Reason::OidcStateInvalid.into());
        }
        let claims = self
            .checked_claims(&discovery, &stored, secret.as_deref(), flow, &callback.code)
            .await?;
        org.end_flow(flow, &claims, &stored, callback, user_agent)
            .await
    }

    /// A session to be stored for whoever a sign-in ends in, made at `now` by the
    /// browser of `user_agent`.
    pub(in crate::app) fn new_session(&self, user_agent: &str, now: i64) -> Session {
        Session {
            id: new_id(),
            created_at: now,
            expires_at: now.saturating_add(self.config().session_max_millis()),
            user_agent: user_agent.to_owned(),
            ..Session::default()
        }
    }

    /// Whether `org_id` names an organization in use that is not the system's: none
    /// other is signed in to, but one that waits to be deleted (`is_open_to_flow`).
    pub(in crate::app) async fn is_organization_in_use(
        &self,
        org_id: &str,
    ) -> Result<bool, StoreError> {
        if !fvoci_model::is_id(org_id) {
            return Ok(false);
        }
        Ok(self
            .store()
            .login_organization(Some(org_id))
            .await?
            .is_some())
    }

    /// The client secret of a provider, opened; `None` for a client without one.
    fn open_client_secret(&self, stored: &StoredProvider) -> Result<Option<String>, LoginFailure> {
        if stored.sealed_client_secret.is_empty() {
            return Ok(None);
        }
        let opened = self.config().secret_key.as_ref().map(|key| {
            key.open(
                &stored.sealed_client_secret,
                &secret_context(&stored.org_id, &stored.issuer, &stored.client_id),
            )
        });
        if let Some(Ok(secret)) = opened {
            return Ok(Some(secret));
        }
        tracing::error!(target: LOG_TARGET, org_id = %stored.org_id, "the client secret of the provider does not open with the server's secret_key");
        Err(Reason::OidcUnavailable.into())
    }

    /// Exchanges the code and checks the ID token that comes for it.
    async fn checked_claims(
        &self,
        discovery: &Discovery,
        stored: &StoredProvider,
        secret: Option<&str>,
        flow: &LoginFlow,
        code: &str,
    ) -> Result<IdClaims, LoginFailure> {
        let redirect_uri = self.oidc_redirect_uri(&stored.org_id);
        let id_token = provider::exchange_code(
            self.oidc_fetcher(),
            discovery,
            Client {
                id: &stored.client_id,
                secret,
            },
            Grant {
                code,
                redirect_uri: &redirect_uri,
                verifier: &flow.pkce_verifier,
            },
        )
        .await
        .map_err(|error| provider_failure(&error, Reason::OidcTokenRefused))?;
        let keys = provider::keys(self.oidc_fetcher(), discovery)
            .await
            .map_err(|error| provider_failure(&error, Reason::OidcTokenRefused))?;
        provider::verify_id_token(
            &id_token,
            &keys,
            Expected {
                issuer: &stored.issuer,
                client_id: &stored.client_id,
                nonce: &flow.nonce,
            },
        )
        .map_err(|error| provider_failure(&error, Reason::OidcTokenInvalid))
    }

    /// Signs the person the provider vouches for in, a member of the handle's
    /// organization: to the account of the identity, which joins the organization if it
    /// is no member and the provider lets newcomers in, or else to a new account; and
    /// stores `session` for it under `digest`. What decides is read again when that is
    /// stored (`Store::finish_oidc_sign_in`): the provider may have changed while the
    /// person was at it.
    pub(in crate::app) async fn sign_in_through(
        &self,
        claims: &IdClaims,
        stored: &StoredProvider,
        ending: Ending<'_>,
        session: &mut Session,
        digest: &str,
    ) -> Result<Ended, LoginFailure> {
        let identity = Identity {
            issuer: &claims.issuer,
            subject: &claims.subject,
        };
        // One read: an account another sign-in stores meanwhile is never taken for a deleted one.
        let tied_to = self
            .store()
            .account_of_identity(identity)
            .await
            .map_err(|error| logged(&error, "looking up an identity"))?;
        // The identity of an account that is deleted: not let in, and not made anew.
        let of_a_deleted_account = match tied_to {
            TiedTo::Account(user) => {
                let account = FoundAccount {
                    user: &user,
                    identity,
                    proved_email: proved_address(claims),
                };
                return self.let_in(account, stored, ending, session, digest).await;
            }
            TiedTo::DeletedAccount => true,
            TiedTo::Nobody => false,
        };
        // A trial ends in the account of the administrator who started it, and makes
        // none: an identity that is nobody's is tied to theirs only where their
        // session shows they signed in through the provider just now
        // (`oidc_pending.rs`), and one of a deleted account not at all.
        if let Ending::Trial(end) = ending {
            if of_a_deleted_account {
                tracing::info!(target: LOG_TARGET, org_id = %stored.org_id, "a trial of pending settings signed in somebody whose account is deleted");
                return Err(Reason::OidcTrialAccount.into());
            }
            return self
                .bind_by_trial(claims, stored, end, session, digest)
                .await
                .map(|applied| Ended {
                    joined: applied.joined,
                    applied: Some(applied),
                });
        }
        if of_a_deleted_account {
            tracing::info!(target: LOG_TARGET, issuer = %claims.issuer, "a sign-in through a provider was for a deleted account");
            return Err(Reason::OidcUnavailable.into());
        }
        if !stored.auto_join {
            return Err(Reason::OidcJoinClosed.into());
        }
        let email = claims
            .email
            .as_deref()
            .map(str::trim)
            .filter(|email| is_email_valid(email))
            .ok_or(Reason::OidcEmailMissing)?;
        if claims.email_verified != Some(true) {
            return Err(Reason::OidcEmailUnverified.into());
        }
        // An account whose own address this is, one with a password: most likely the
        // same person, who is to sign in to it and link the provider to it, not to have
        // two accounts. What a provider gave for another account is no account's
        // address, and stands in nobody's way. An account that waits to be deleted has
        // its address still: its person signs in to it, and takes the asking back. So
        // has one that is being erased, until that ends.
        match self.store().is_address_held(email).await {
            Ok(true) => return Err(Reason::OidcEmailTaken.into()),
            Ok(false) => {}
            Err(error) => return Err(logged(&error, "looking up an email address")),
        }
        let newcomer = Newcomer {
            claims,
            identity,
            email,
        };
        self.make_account(newcomer, stored, ending, session, digest)
            .await
    }

    /// Signs in to the account of the identity, which joins the handle's organization
    /// if it is no member and the provider lets newcomers in. A registration that
    /// waits at the address the provider vouches for is removed with it.
    pub(in crate::app) async fn let_in(
        &self,
        found: FoundAccount<'_>,
        stored: &StoredProvider,
        ending: Ending<'_>,
        session: &mut Session,
        digest: &str,
    ) -> Result<Ended, LoginFailure> {
        let FoundAccount {
            user,
            identity,
            proved_email,
        } = found;
        let account = OidcAccount::Known {
            user_id: &user.id,
            password_hash: &user.password_hash,
            identity,
            proved_email,
        };
        let (joined, applied) = self
            .finish_in_store(stored, ending, account, session, digest)
            .await
            .map_err(|error| logged(&error, "storing a sign-in"))?
            .map_err(|refusal| refused(refusal, stored))?;
        if joined {
            tracing::info!(target: LOG_TARGET, user_id = %user.id, org_id = %stored.org_id, "an account joined the organization by signing in through its provider");
        }
        Ok(Ended { applied, joined })
    }

    /// Stores the end of a sign-in as `ending` says: a session through the provider as
    /// it is, or through the pending settings, which become the provider's.
    pub(in crate::app) async fn finish_in_store(
        &self,
        stored: &StoredProvider,
        ending: Ending<'_>,
        account: OidcAccount<'_>,
        session: &mut Session,
        digest: &str,
    ) -> Result<Result<(bool, Option<Applied>), OidcRefusal>, StoreError> {
        Ok(match ending {
            Ending::SignIn => self
                .store()
                .finish_oidc_sign_in(&stored.id, stored.revision, account, session, digest)
                .await?
                .map(|joined| (joined, None)),
            Ending::Trial(end) => {
                // A trial makes no account: one that came to make one is no trier's.
                let OidcAccount::Known {
                    user_id,
                    password_hash,
                    identity,
                    ..
                } = account
                else {
                    return Ok(Err(OidcRefusal::NotTheTrier));
                };
                let tried = Tried::Known {
                    user_id,
                    password_hash,
                    identity,
                };
                self.store()
                    .finish_oidc_trial(self.trial_of(stored, end), tried, session, digest)
                    .await?
                    .map(|applied| (applied.joined, Some(applied)))
            }
        })
    }
}

/// Checks that what came back for `flow` came to its own organization's address, and
/// with a code: no error of the provider's, and nothing exchanged otherwise.
fn came_back_with_a_code(flow: &LoginFlow, callback: &Callback) -> Result<(), LoginFailure> {
    // Came back to the address of another organization than the one it was started
    // for: an answer of one organization's provider handed to another's.
    if callback.org_id != flow.org_id {
        tracing::info!(target: LOG_TARGET, org_id = %flow.org_id, "a sign-in came back to the address of another organization");
        return Err(Reason::OidcStateInvalid.into());
    }
    if let Some(error) = &callback.error {
        // The provider's code of the error, short, for the log only.
        let error: String = error.chars().take(64).collect();
        tracing::info!(target: LOG_TARGET, org_id = %flow.org_id, error, "the provider did not let the person sign in");
        return Err(Reason::OidcDenied.into());
    }
    if callback.code.is_empty() {
        return Err(Reason::OidcTokenRefused.into());
    }
    Ok(())
}
