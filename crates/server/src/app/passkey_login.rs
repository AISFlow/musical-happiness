//! Signing in with a passkey: a discoverable credential that the authenticator offers
//! for the server, without a name typed.
//!
//! The options name no account, and so tell nothing of any: they are the same for
//! everybody (but their challenge). The answer finds its account by the credential and
//! the user handle the passkey was made with, which have to agree. Every answer that
//! does not hold is refused alike (`passkey_refused`), counted by where it comes from
//! as a failed login is. A session made so is stepped up as it is made.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::passkey::{PasskeyAssertion, PasskeyRequestOptions};
use fvoci_model::{Session, new_id};
use fvoci_store::{ChallengePurpose, PasskeyUse, StoredPasskey};

use super::App;
use super::passkeys::{ceremony_timeout, new_challenge, refused, take_challenge};
use crate::auth::limiter::RetryAfter;
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::auth::webauthn::{self, PublicKey, ReadAssertion, Stored};
use crate::error::AppError;

/// The most challenges to sign in the server holds for nobody at once: past them, it
/// gives out no more until some end (in five minutes at the most).
const OPEN_LOGIN_CHALLENGES_MAX: i64 = 10_000;

impl App {
    /// The options of the ceremony that signs in with a passkey: a challenge, and no
    /// account named. Counted by where the request comes from, as a login is.
    ///
    /// # Errors
    ///
    /// Returns 429 for an address that asked too often, or a server holding as many
    /// challenges as it does, 409 (`passkeys_unavailable`), and the store's error.
    pub async fn passkey_login_options(
        &self,
        address: Option<IpAddr>,
    ) -> Result<PasskeyRequestOptions, AppError> {
        let party = self.party()?;
        let _turn = self
            .login_limiter()
            .admit_from_address(address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        if self.store().open_login_challenges(now_millis()).await? >= OPEN_LOGIN_CHALLENGES_MAX {
            return Err(AppError::rate_limited(std::time::Duration::from_secs(60)));
        }
        let challenge = new_challenge(self, ChallengePurpose::Login, None).await?;
        Ok(PasskeyRequestOptions {
            challenge,
            rp_id: party.id,
            timeout: ceremony_timeout(),
            allow_credentials: Vec::new(),
            user_verification: "required".to_owned(),
        })
    }

    /// Signs in with a passkey's answer to a challenge of [`App::passkey_login_options`]
    /// and returns the new session's token.
    ///
    /// # Errors
    ///
    /// Returns 400 (`passkey_refused`) for an answer that does not hold, whatever is
    /// wrong with it, 429 for an address that tried too often, 409
    /// (`passkeys_unavailable`), and the store's error.
    pub async fn login_with_passkey(
        &self,
        assertion: &PasskeyAssertion,
        user_agent: &str,
        address: Option<IpAddr>,
    ) -> Result<String, AppError> {
        let party = self.party()?;
        let attempt = self
            .login_limiter()
            .admit_login(&[], address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        let result = self
            .check_passkey_login(&party, assertion, user_agent)
            .await;
        if result.is_err() {
            attempt.failed(Instant::now());
        }
        result
    }

    async fn check_passkey_login(
        &self,
        party: &webauthn::RelyingParty,
        assertion: &PasskeyAssertion,
        user_agent: &str,
    ) -> Result<String, AppError> {
        let read = webauthn::read_assertion(party, assertion).map_err(refused)?;
        let now = now_millis();
        take_challenge(self, &read.client_data, ChallengePurpose::Login, now).await?;
        let stored = self
            .store()
            .passkey_by_credential(&read.credential_id)
            .await?
            .filter(|stored| handle_is_of(&read, stored))
            .ok_or_else(|| refused(webauthn::Refused::Malformed("credential")))?;
        let key = PublicKey::from_stored(&stored.public_key)
            .map_err(|_| refused(webauthn::Refused::Algorithm))?;
        let asserted = webauthn::verify_assertion(
            party,
            &read,
            Stored {
                key: &key,
                sign_count: stored.sign_count,
                backup_eligible: stored.backup_eligible,
            },
        )
        .map_err(refused)?;
        let token = new_secret();
        let session = Session {
            id: new_id(),
            user_id: stored.user_id.clone(),
            created_at: now,
            expires_at: now.saturating_add(self.config().session_max_millis()),
            user_agent: user_agent.to_owned(),
            ..Session::default()
        };
        let used = PasskeyUse {
            passkey_id: &stored.id,
            seen_count: stored.sign_count,
            sign_count: asserted.sign_count,
            backed_up: asserted.backed_up,
            now,
        };
        if !self
            .store()
            .sign_in_with_passkey(&session, &token_digest(&token), used)
            .await?
        {
            return Err(refused(webauthn::Refused::Counter));
        }
        tracing::info!(user_id = %stored.user_id, passkey_id = %stored.id, "signed in with a passkey");
        Ok(token)
    }
}

/// Whether the user handle of the answer is the passkey's account's: the 16 bytes of
/// its identifier. A sign-in has to give it; a discoverable passkey always does.
fn handle_is_of(read: &ReadAssertion, stored: &StoredPasskey) -> bool {
    let Ok(account) = uuid::Uuid::parse_str(&stored.user_id) else {
        return false;
    };
    read.user_handle.as_deref() == Some(account.as_bytes().as_slice())
}
