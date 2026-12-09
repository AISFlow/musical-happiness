//! An account's passkeys: making one (after a step-up), naming it, and removing it
//! (not the account's last way in), and the parts of a ceremony every one shares: the
//! server as relying party, and its challenges.

use fvoci_model::passkey::{
    NewPasskey, PASSKEY_CEREMONY_MILLIS, PASSKEYS_PER_ACCOUNT_MAX, Passkey, PasskeyAlgorithm,
    PasskeyAuthenticatorSelection, PasskeyCreationOptions, PasskeyDescriptor, PasskeyRelyingParty,
    PasskeyRename, PasskeyUser, passkey_label,
};
use fvoci_model::{Session, User, new_id};
use fvoci_store::{
    ChallengeHolder, ChallengePurpose, MailDraft, NewChallenge, PasskeyAdded, PasskeyRemoved,
    PasskeyToAdd, TakenChallenge,
};

use super::App;
use super::mail::{Mailer, PasskeyAddedMail};
use super::oidc_pending::{FRESH_SIGN_IN_MILLIS, require_fresh_sign_in};
use super::step_up::{StepUpRule, require_step_up};
use crate::auth::now_millis;
use crate::auth::webauthn::{self, ALGORITHMS, ClientData, RelyingParty};
use crate::error::{AppError, Reason};

/// What the browser shows of the server as the relying party.
const RELYING_PARTY_NAME: &str = "fvoci";

impl App {
    /// The server as the relying party of WebAuthn, if browsers make passkeys for its
    /// `server_url`.
    pub(crate) fn relying_party(&self) -> Option<RelyingParty> {
        RelyingParty::of_server_url(&self.config().server_url)
    }

    /// The relying party, or 409 (`passkeys_unavailable`).
    pub(super) fn party(&self) -> Result<RelyingParty, AppError> {
        self.relying_party().ok_or_else(|| {
            AppError::conflict("this server is at an address browsers make no passkeys for")
                .with_reason(Reason::PasskeysUnavailable)
        })
    }

    /// The passkeys of the session's account, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn my_passkeys(&self, session: &Session) -> Result<Vec<Passkey>, AppError> {
        Ok(self.store().passkeys_of_user(&session.user_id).await?)
    }

    /// The options of the ceremony that makes a passkey for the session's account. Asked
    /// of a session that stepped up in the last 15 minutes, or, for an account that has
    /// no password and no passkey yet, of one its provider made in the last five.
    ///
    /// # Errors
    ///
    /// Returns 403 (`step_up_required`, `sign_in_again`) without that, 400
    /// (`too_many_passkeys`) for an account that has as many as one may, 409
    /// (`passkeys_unavailable`), and the store's error.
    pub async fn passkey_creation_options(
        &self,
        session: &Session,
    ) -> Result<PasskeyCreationOptions, AppError> {
        let party = self.party()?;
        let user = self.user(&session.user_id).await?;
        let existing = self.store().passkey_credentials_of_user(&user.id).await?;
        require_proof_to_make(session, &user, &existing)?;
        if existing.len() >= PASSKEYS_PER_ACCOUNT_MAX {
            return Err(too_many_passkeys());
        }
        let holder = ChallengeHolder {
            user_id: &session.user_id,
            session_id: &session.id,
        };
        let challenge = new_challenge(self, ChallengePurpose::Register, Some(holder)).await?;
        Ok(PasskeyCreationOptions {
            challenge,
            rp: PasskeyRelyingParty {
                id: party.id,
                name: RELYING_PARTY_NAME.to_owned(),
            },
            user: passkey_user(&user)?,
            pub_key_cred_params: ALGORITHMS
                .iter()
                .map(|alg| PasskeyAlgorithm {
                    kind: "public-key".to_owned(),
                    alg: *alg,
                })
                .collect(),
            timeout: ceremony_timeout(),
            exclude_credentials: existing
                .into_iter()
                .map(|(id, transports)| PasskeyDescriptor {
                    kind: "public-key".to_owned(),
                    id: webauthn::encode(&id),
                    transports,
                })
                .collect(),
            authenticator_selection: PasskeyAuthenticatorSelection {
                resident_key: "required".to_owned(),
                require_resident_key: true,
                user_verification: "required".to_owned(),
            },
            attestation: "none".to_owned(),
        })
    }

    /// Keeps the passkey the browser made in answer to the session's options.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `label` for a name that is none, 400 (`passkey_refused`) for a
    /// registration that does not hold or a credential that is kept already, 400
    /// (`too_many_passkeys`), 409 (`passkeys_unavailable`), and the store's error.
    pub async fn register_passkey(
        &self,
        session: &Session,
        new: &NewPasskey,
    ) -> Result<Passkey, AppError> {
        let party = self.party()?;
        let label = passkey_label(&new.label).ok_or_else(|| {
            AppError::bad_request("a passkey's name is 1 to 64 characters").with_field("label")
        })?;
        let client_data =
            webauthn::registration_client_data(&party, &new.credential).map_err(refused)?;
        let now = now_millis();
        let taken = take_challenge(self, &client_data, ChallengePurpose::Register, now).await?;
        if !taken.is_of(&session.user_id, &session.id) {
            return Err(refused(webauthn::Refused::Malformed("challenge")));
        }
        // Fast-fail proof check before WebAuthn verification; the store re-verifies
        // the session, existing passkeys, and authorizing passkey atomically under lock.
        let user = self.user(&session.user_id).await?;
        let existing = self.store().passkey_credentials_of_user(&user.id).await?;
        require_proof_to_make(session, &user, &existing)?;
        let made = webauthn::verify_registration(&party, &new.credential).map_err(refused)?;
        let notice = if self.config().mail_enabled() {
            let id = new_id();
            let payload = Mailer::payload(&PasskeyAddedMail {
                label: label.clone(),
            })?;
            Some((id, payload))
        } else {
            None
        };
        let draft = notice
            .as_ref()
            .map(|(id, payload)| MailDraft { id, payload });
        let added = self
            .store()
            .add_passkey(
                PasskeyToAdd {
                    user_id: &session.user_id,
                    session_id: &session.id,
                    fresh_sign_in_millis: FRESH_SIGN_IN_MILLIS,
                    credential_id: &made.credential_id,
                    public_key: &made.cose_key,
                    algorithm: made.algorithm,
                    sign_count: made.sign_count,
                    backup_eligible: made.backup_eligible,
                    backed_up: made.backed_up,
                    transports: &transports_of(&new.credential.response.transports),
                    label: &label,
                    now: now_millis(),
                },
                draft,
            )
            .await?;
        match added {
            PasskeyAdded::Added(passkey) => {
                if notice.is_some() && !user.email.is_empty() {
                    self.wake_mail();
                }
                tracing::info!(user_id = %session.user_id, passkey_id = %passkey.id, "an account made a passkey");
                Ok(passkey)
            }
            PasskeyAdded::Limit => Err(too_many_passkeys()),
            PasskeyAdded::Taken => Err(refused(webauthn::Refused::Malformed("credential"))),
            PasskeyAdded::AccountGone => Err(AppError::not_found("account")),
            PasskeyAdded::SessionEnded => Err(AppError::unauthorized("the session has ended")),
            PasskeyAdded::StepUpRequired => Err(AppError::forbidden(
                "show the account's password or a passkey again first",
            )
            .with_reason(Reason::StepUpRequired)),
            PasskeyAdded::PasskeyStepUpRequired => Err(AppError::forbidden(
                "step up with a passkey: the organization requires passkeys",
            )
            .with_reason(Reason::PasskeyStepUpRequired)),
            PasskeyAdded::SignInAgain => Err(AppError::forbidden(
                "sign in through the provider again to make a passkey",
            )
            .with_reason(Reason::SignInAgain)),
        }
    }

    /// Gives a passkey of the session's account another name.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `label`, 404 for a passkey the account has not, and the
    /// store's error.
    pub async fn rename_passkey(
        &self,
        session: &Session,
        passkey_id: &str,
        rename: &PasskeyRename,
    ) -> Result<(), AppError> {
        let label = passkey_label(&rename.label).ok_or_else(|| {
            AppError::bad_request("a passkey's name is 1 to 64 characters").with_field("label")
        })?;
        if self
            .store()
            .rename_passkey(&session.user_id, passkey_id, &label)
            .await?
        {
            Ok(())
        } else {
            Err(AppError::not_found("passkey"))
        }
    }

    /// Removes a passkey of the session's account, after a step-up, and ends the
    /// sessions made with it; not the account's last way in.
    ///
    /// # Errors
    ///
    /// Returns 403 (`step_up_required`), 404 for a passkey the account has not, 409
    /// (`last_sign_in`) for its last way in, and the store's error.
    pub async fn remove_passkey(
        &self,
        session: &Session,
        passkey_id: &str,
    ) -> Result<(), AppError> {
        require_step_up(session, now_millis(), StepUpRule::Any)?;
        match self
            .store()
            .remove_passkey(&session.user_id, passkey_id)
            .await?
        {
            PasskeyRemoved::Removed(ended) => {
                self.ws().close(ended.into_scope());
                tracing::info!(user_id = %session.user_id, %passkey_id, "an account removed a passkey");
                Ok(())
            }
            PasskeyRemoved::NotFound => Err(AppError::not_found("passkey")),
            PasskeyRemoved::LastWayIn => Err(AppError::conflict(
                "the passkey is the account's last way in: it has no password and no other identity",
            )
            .with_reason(Reason::LastSignIn)),
        }
    }
}

/// Refuses to make a passkey for a session that has not proved its account lately: a
/// passkey step-up whenever the account already has a passkey (`!existing.is_empty()`),
/// any step-up when registering the first passkey on an account with a password, or a
/// fresh sign-in through its provider for a passwordless account without passkeys.
fn require_proof_to_make<T>(
    session: &Session,
    user: &User,
    existing: &[T],
) -> Result<(), AppError> {
    let now = now_millis();
    if !existing.is_empty() {
        require_step_up(session, now, StepUpRule::PasskeyOnly)?;
        return Ok(());
    }
    let has_password = !user.password_hash.is_empty() && user.password_locked_at.is_none();
    if has_password || session.step_up.is_some() {
        require_step_up(session, now, StepUpRule::Any)?;
        Ok(())
    } else {
        require_fresh_sign_in(session, now, "make a passkey")
    }
}

/// Gives out a challenge for `purpose`, bound to `holder` unless it is to sign in, and
/// returns it base64url.
pub(super) async fn new_challenge(
    app: &App,
    purpose: ChallengePurpose,
    holder: Option<ChallengeHolder<'_>>,
) -> Result<String, AppError> {
    let mut challenge = [0_u8; 32];
    getrandom::fill(&mut challenge)
        .map_err(|error| AppError::internal(format!("no random bytes for a challenge: {error}")))?;
    let now = now_millis();
    app.store()
        .give_webauthn_challenge(NewChallenge {
            challenge: &challenge,
            purpose,
            session: holder,
            now,
            expires_at: now.saturating_add(PASSKEY_CEREMONY_MILLIS),
        })
        .await?;
    Ok(webauthn::encode(&challenge))
}

/// Takes the challenge the client data answers, given out for `purpose`: refused as
/// any answer that does not hold if it was not, was taken, or ended.
pub(super) async fn take_challenge(
    app: &App,
    client_data: &ClientData,
    purpose: ChallengePurpose,
    now: i64,
) -> Result<TakenChallenge, AppError> {
    if client_data.challenge.len() != 32 {
        return Err(refused(webauthn::Refused::Malformed("challenge")));
    }
    app.store()
        .take_webauthn_challenge(&client_data.challenge, purpose, now)
        .await?
        .ok_or_else(|| refused(webauthn::Refused::Malformed("challenge")))
}

/// The one answer to a ceremony that does not hold, whatever is wrong with it: 400
/// (`passkey_refused`). What was wrong goes to the log.
pub(super) fn refused(why: webauthn::Refused) -> AppError {
    tracing::info!(%why, "a passkey's answer was refused");
    AppError::bad_request("the passkey's answer does not hold; start again")
        .with_reason(Reason::PasskeyRefused)
}

/// How long the browser is given, as the options write it.
pub(super) fn ceremony_timeout() -> u32 {
    u32::try_from(PASSKEY_CEREMONY_MILLIS).unwrap_or(u32::MAX)
}

fn too_many_passkeys() -> AppError {
    AppError::bad_request("the account has as many passkeys as one may")
        .with_reason(Reason::TooManyPasskeys)
        .with_limit(u64::try_from(PASSKEYS_PER_ACCOUNT_MAX).unwrap_or(u64::MAX))
}

/// The account as the authenticator keeps it: its identifier's 16 bytes as the user
/// handle, which a sign-in gives back.
fn passkey_user(user: &User) -> Result<PasskeyUser, AppError> {
    let handle = uuid::Uuid::parse_str(&user.id)
        .map_err(|_| AppError::internal("an account's identifier is no UUID"))?;
    let name = if user.email.is_empty() {
        user.username.clone()
    } else {
        user.email.clone()
    };
    let display_name = if user.display_name.is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    };
    Ok(PasskeyUser {
        id: webauthn::encode(handle.as_bytes()),
        name,
        display_name,
    })
}

/// The transports a browser said, those WebAuthn names and no more than five.
fn transports_of(said: &[String]) -> Vec<String> {
    const KNOWN: [&str; 6] = ["ble", "hybrid", "internal", "nfc", "smart-card", "usb"];
    let mut kept: Vec<String> = said
        .iter()
        .filter(|transport| KNOWN.contains(&transport.as_str()))
        .take(KNOWN.len())
        .cloned()
        .collect();
    kept.sort();
    kept.dedup();
    kept
}
