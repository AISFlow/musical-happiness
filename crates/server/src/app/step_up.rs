//! Stepping a session up: showing the account's password (`confirmPassword`) or one of
//! its passkeys, recently, before what is not to be done by whoever finds a session
//! open: the operator's console, making or removing a passkey, deleting an organization
//! or keeping it, giving the own space to a token.
//!
//! A step-up stands for [`STEP_UP_WINDOW_MILLIS`]. A session made by signing in with a
//! passkey is stepped up as it is made: one tap of the authenticator is all it takes.
//! An organization that requires passkeys takes only a passkey's step-up for what its
//! administrators do there ([`StepUpRule::PasskeyOnly`]).

use fvoci_model::Session;
use fvoci_model::passkey::{
    PasskeyAssertion, PasskeyDescriptor, PasskeyRequestOptions, STEP_UP_WINDOW_MILLIS, StepUp,
    StepUpMethod, StepUpState,
};
use fvoci_store::{ChallengeHolder, ChallengePurpose, PasskeyUse};

use super::App;
use super::passkeys::{ceremony_timeout, new_challenge, refused, take_challenge};
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::auth::webauthn::{self, PublicKey, Stored};
use crate::error::{AppError, Reason};

/// What a step-up has to be to stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepUpRule {
    /// The password or a passkey.
    Any,
    /// A passkey: the organization requires passkeys.
    PasskeyOnly,
}

/// Refuses a session that has not stepped up within [`STEP_UP_WINDOW_MILLIS`] of `now`,
/// as `rule` has it: 403 with the reason `step_up_required`, or
/// `passkey_step_up_required` where only a passkey's would do and the session showed a
/// password.
pub(crate) fn require_step_up(
    session: &Session,
    now: i64,
    rule: StepUpRule,
) -> Result<StepUp, AppError> {
    let recent = session
        .step_up
        .filter(|step_up| step_up.within(now, STEP_UP_WINDOW_MILLIS));
    match (recent, rule) {
        (Some(step_up), StepUpRule::Any) => Ok(step_up),
        (Some(step_up), StepUpRule::PasskeyOnly) if step_up.method == StepUpMethod::Passkey => {
            Ok(step_up)
        }
        (_, StepUpRule::PasskeyOnly) => Err(AppError::forbidden(
            "step up with a passkey: the organization requires passkeys",
        )
        .with_reason(Reason::PasskeyStepUpRequired)),
        (None, StepUpRule::Any) => Err(AppError::forbidden(
            "show the account's password or a passkey again first",
        )
        .with_reason(Reason::StepUpRequired)),
    }
}

impl App {
    /// What the session of `session` can step up with, and its last step-up if it
    /// stands.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn step_up_state(&self, session: &Session) -> Result<StepUpState, AppError> {
        let user = self.user(&session.user_id).await?;
        let recent = session
            .step_up
            .filter(|step_up| step_up.within(now_millis(), STEP_UP_WINDOW_MILLIS));
        let passkey = self.relying_party().is_some()
            && !self
                .store()
                .passkey_credentials_of_user(&user.id)
                .await?
                .is_empty();
        Ok(StepUpState {
            stepped_up_at: recent.map(|step_up| step_up.at),
            method: recent.map(|step_up| step_up.method),
            window_millis: STEP_UP_WINDOW_MILLIS,
            password: !user.password_hash.is_empty() && user.password_locked_at.is_none(),
            passkey,
        })
    }

    /// The options of the ceremony that steps the session up with one of its account's
    /// passkeys, which they name.
    ///
    /// # Errors
    ///
    /// Returns 409 (`passkeys_unavailable`) on a server at an address browsers make no
    /// passkeys for, 404 for an account that has none, and the store's error.
    pub async fn passkey_step_up_options(
        &self,
        session: &Session,
    ) -> Result<PasskeyRequestOptions, AppError> {
        let party = self.party()?;
        let allowed = self
            .store()
            .passkey_credentials_of_user(&session.user_id)
            .await?;
        if allowed.is_empty() {
            return Err(AppError::not_found("passkey"));
        }
        let holder = ChallengeHolder {
            user_id: &session.user_id,
            session_id: &session.id,
        };
        let challenge = new_challenge(self, ChallengePurpose::StepUp, Some(holder)).await?;
        Ok(PasskeyRequestOptions {
            challenge,
            rp_id: party.id,
            timeout: ceremony_timeout(),
            allow_credentials: allowed
                .into_iter()
                .map(|(id, transports)| PasskeyDescriptor {
                    kind: "public-key".to_owned(),
                    id: webauthn::encode(&id),
                    transports,
                })
                .collect(),
            user_verification: "required".to_owned(),
        })
    }

    /// Steps the session up with the answer of one of its account's passkeys to the
    /// challenge it was given, and returns the token it goes on under: the one it had is
    /// let go of, as a password shown lets it go ([`App::confirm_session_password`]), so
    /// that a copy of it taken before steps nothing up.
    ///
    /// # Errors
    ///
    /// Returns 400 (`passkey_refused`) for an answer that does not hold, whatever is
    /// wrong with it, 409 (`passkeys_unavailable`), and the store's error.
    pub async fn step_up_with_passkey(
        &self,
        session: &Session,
        assertion: &PasskeyAssertion,
    ) -> Result<String, AppError> {
        let party = self.party()?;
        let read = webauthn::read_assertion(&party, assertion).map_err(refused)?;
        let now = now_millis();
        let taken = take_challenge(self, &read.client_data, ChallengePurpose::StepUp, now).await?;
        if !taken.is_of(&session.user_id, &session.id) {
            return Err(refused(webauthn::Refused::Malformed("challenge")));
        }
        let Some(stored) = self
            .store()
            .passkey_by_credential(&read.credential_id)
            .await?
            .filter(|stored| stored.user_id == session.user_id)
        else {
            return Err(refused(webauthn::Refused::Malformed("credential")));
        };
        let key = PublicKey::from_stored(&stored.public_key)
            .map_err(|_| refused(webauthn::Refused::Algorithm))?;
        let asserted = webauthn::verify_assertion(
            &party,
            &read,
            Stored {
                key: &key,
                sign_count: stored.sign_count,
                backup_eligible: stored.backup_eligible,
            },
        )
        .map_err(refused)?;
        let used = PasskeyUse {
            passkey_id: &stored.id,
            seen_count: stored.sign_count,
            sign_count: asserted.sign_count,
            backed_up: asserted.backed_up,
            now,
        };
        let rotated = new_secret();
        if !self
            .store()
            .step_up_with_passkey(&session.id, &session.user_id, used, &token_digest(&rotated))
            .await?
        {
            return Err(refused(webauthn::Refused::Counter));
        }
        tracing::info!(user_id = %session.user_id, session_id = %session.id, "a session stepped up with a passkey");
        self.ws().session_gave_password(&session.id, &rotated);
        Ok(rotated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(step_up: Option<StepUp>) -> Session {
        Session {
            step_up,
            ..Session::default()
        }
    }

    #[test]
    fn a_step_up_stands_for_its_window_and_a_passkey_rule_takes_only_a_passkey() {
        let now = 10 * STEP_UP_WINDOW_MILLIS;
        let password = StepUp {
            at: now - STEP_UP_WINDOW_MILLIS,
            method: StepUpMethod::Password,
        };
        let passkey = StepUp {
            at: now - 1,
            method: StepUpMethod::Passkey,
        };
        let stale = StepUp {
            at: now - STEP_UP_WINDOW_MILLIS - 1,
            method: StepUpMethod::Passkey,
        };
        let reason =
            |result: Result<StepUp, AppError>| result.err().and_then(|error| error.reason());
        assert!(require_step_up(&session(Some(password)), now, StepUpRule::Any).is_ok());
        assert!(require_step_up(&session(Some(passkey)), now, StepUpRule::PasskeyOnly).is_ok());
        assert_eq!(
            reason(require_step_up(
                &session(Some(password)),
                now,
                StepUpRule::PasskeyOnly
            )),
            Some(Reason::PasskeyStepUpRequired)
        );
        assert_eq!(
            reason(require_step_up(&session(Some(stale)), now, StepUpRule::Any)),
            Some(Reason::StepUpRequired)
        );
        assert_eq!(
            reason(require_step_up(&session(None), now, StepUpRule::Any)),
            Some(Reason::StepUpRequired)
        );
    }
}
