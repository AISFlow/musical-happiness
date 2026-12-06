//! Recovering native accounts with one-hour, single-use reset links.

use std::net::IpAddr;
use std::time::Instant;

use tracing::Instrument as _;

use fvoci_model::{MailKind, new_id};
use fvoci_store::{ClaimedMail, NewMail};
use serde::{Deserialize, Serialize};

use super::language::Language;
use super::mail::{Content, Letter, Mailer, SecretLink, SecretPage, Written};
use crate::auth::limiter::RetryAfter;

use super::App;
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::error::AppError;
use crate::metrics::ResetMailDrop;

impl App {
    /// Creates a reset link for an operator to deliver through the administration socket,
    /// recorded as theirs in each organization of the user
    /// ([`fvoci_store::Store::create_password_reset_by_operator`]).
    ///
    /// An account that waits to be deleted gets one too: with it its person signs in and
    /// may take the deletion back.
    ///
    /// # Errors
    /// Returns not found for an unavailable account, or the storage error.
    pub async fn password_reset_link(&self, username: &str) -> Result<String, AppError> {
        self.password_reset_link_with_audit(username, None).await
    }

    /// As [`App::password_reset_link`], optionally committing `operator_audit` (bound to
    /// the target `user.id`) in the same transaction.
    ///
    /// # Errors
    ///
    /// As [`App::password_reset_link`].
    pub(crate) async fn password_reset_link_with_audit(
        &self,
        username: &str,
        operator_audit: Option<&fvoci_store::NewOperatorAudit<'_>>,
    ) -> Result<String, AppError> {
        let user = self.store().account_by_username(username).await?;
        let bound_audit = operator_audit.map(|entry| {
            let mut copy = entry.clone();
            copy.subject_user_id = Some(user.id.as_str());
            copy
        });
        let link = self
            .reset_link_for(&user.id, Asked::ByOperator(bound_audit.as_ref()))
            .await?;
        Ok(link.into_string())
    }

    async fn reset_link_for(
        &self,
        user_id: &str,
        asked: Asked<'_>,
    ) -> Result<SecretLink, AppError> {
        let token = new_secret();
        let (digest, now) = (token_digest(&token), now_millis());
        let store = self.store();
        let stored = match asked {
            Asked::ByOperator(operator_audit) => {
                store
                    .create_password_reset_by_operator(user_id, &digest, now, operator_audit)
                    .await?
            }
            Asked::ByMail { to, mail } => {
                store
                    .create_mailed_password_reset(user_id, to, &digest, now, mail)
                    .await?
            }
        };
        if !stored {
            return Err(AppError::not_found("account with a password"));
        }
        Ok(SecretLink::new(
            self.settings().server_url(),
            SecretPage::ResetPassword,
            &token,
        ))
    }

    /// Admits recovery identically for existing and absent accounts and returns unstarted work.
    /// The HTTP adapter releases this work only after handing off its response.
    ///
    /// Requests are limited by their address only, as logins are by theirs: a limit on
    /// the email would lock its owner out for whoever asks in their name. The hourly
    /// limit (`mail_reset_per_account_hour`) is counted in the background before looking
    /// up the account, and requests that mail nothing still take their turn of the pace
    /// (`Mailer::pass`), so neither the answer nor the timing of later mail reveals
    /// whether an account with a password has that address.
    ///
    /// # Errors
    /// Returns 404 without mail, 400 for a malformed email, or 429 for too many
    /// requests from this address, independently of login limits.
    pub fn prepare_password_reset(
        &self,
        email: &str,
        language: &str,
        address: Option<IpAddr>,
    ) -> Result<impl Future<Output = ()> + Send + 'static + use<>, AppError> {
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
        }
        let email = email.trim().to_lowercase();
        if !fvoci_model::is_email_valid(&email) {
            return Err(
                AppError::bad_request("a valid email address is required").with_field("email")
            );
        }
        // Counted against the address as it is admitted; nothing is counted at the email.
        let _request = self
            .inner
            .reset_limiter
            .admit_from_address(address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        let app = self.clone();
        let requested = Language::written_in(language);
        // HTTP releases the work after the request's span has closed: it goes on in it,
        // so that its lines, and the message it queues, name the request.
        Ok(async move {
            // The cause is the store's: what became of the message is told where it is sent.
            if let Err(error) = app.mail_password_reset(&email, requested).await {
                tracing::warn!(%error, "password recovery delivery failed");
            }
        }
        .in_current_span())
    }

    async fn mail_password_reset(
        &self,
        email: &str,
        requested: Option<Language>,
    ) -> Result<(), AppError> {
        // Counted at the address before anything is known of it: the hourly limit does
        // not tell whether an account with a password has this address.
        if !self.inner.mail.count_reset(email) {
            tracing::info!("password recovery mail dropped: the address's hourly limit");
            self.metrics()
                .password_reset_mail_dropped(ResetMailDrop::AccountLimit);
            return Ok(());
        }
        // An account that waits to be deleted is sent one as one in use is: the way back
        // is signing in, which needs a password its person may have forgotten.
        let user = match self.store().account_by_email(email).await {
            Ok(user) if !user.password_hash.is_empty() => user,
            Ok(_) => {
                self.spawn_background(self.inner.mail.pass(MailKind::PasswordReset));
                return Ok(());
            }
            Err(error) if error.is_not_found() => {
                // The turn of the pace a link would have taken is taken: how long the
                // next message to anybody waits tells nothing either.
                self.spawn_background(self.inner.mail.pass(MailKind::PasswordReset));
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let settings = self.user_settings(&user.id).await?;
        let language =
            Language::first_of([Language::written_in(settings.language.as_str()), requested]);
        let id = new_id();
        let payload = Mailer::payload(&InLanguage {
            language: language.tag().to_owned(),
        })?;
        // The cause is this request, which writes nothing: the message is queued alone.
        self.store()
            .queue_mail(&[NewMail {
                id: &id,
                kind: MailKind::PasswordReset,
                recipient: &user.email,
                user_id: Some(&user.id),
                org_id: None,
                payload: &payload,
                now: now_millis(),
            }])
            .await?;
        self.wake_mail();
        Ok(())
    }

    /// Writes the reset message `mail` as its attempt comes: with a fresh single-use link,
    /// made only while the address it goes to is still the account's (a change of it
    /// confirmed while the message waited withdraws it) and the message was not withdrawn
    /// (as a password set meanwhile does). Earlier reset links for the account remain
    /// valid until any one is used (which ends them all) or expires.
    pub(super) async fn write_password_reset(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<InLanguage>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Withdrawn);
        };
        let asked = Asked::ByMail {
            to: &mail.recipient,
            mail: &mail.id,
        };
        match self.reset_link_for(user_id, asked).await {
            Ok(link) => Ok(Written::Letter(
                Letter {
                    to: mail.recipient.clone(),
                    content: Content::reset(&link, fields.language()),
                },
                None,
            )),
            Err(error) if error.is_not_found() => Ok(Written::Withdrawn),
            Err(error) => Err(error),
        }
    }

    /// Sets the password proved by a reset token and closes every session and live
    /// connection. Who holds the token proved the mailbox, or was given the link by an
    /// operator, so the sign-in lock that others' guesses at the old password left on
    /// the account ends too, with the wait of this address at it.
    ///
    /// # Errors
    /// Returns 400 for an invalid password or unavailable token, 429 for too many
    /// attempts, or the storage error. An unavailable token never changes a password.
    pub async fn finish_password_reset(
        &self,
        token: &str,
        password: &str,
        address: Option<IpAddr>,
    ) -> Result<(), AppError> {
        let _attempt = self.admit_registration(address)?;
        fvoci_model::check_new_password(password)?;
        let digest = token_digest(token);
        let invalid_link =
            || AppError::bad_request("the reset link is invalid or expired").with_field("token");
        let (username, email) = self
            .store()
            .password_reset_account(&digest, now_millis())
            .await?
            .ok_or_else(invalid_link)?;
        fvoci_model::check_new_password_for(password, Some(&username), Some(&email))?;
        let hash = self.hash(password).await?;
        let fvoci_store::PasswordSet { user_id, ended } = self
            .store()
            .consume_password_reset(&digest, &hash, now_millis())
            .await?
            .ok_or_else(invalid_link)?;
        self.ws().close(ended.into_scope());
        match self.store().account_by_id(&user_id).await {
            Ok(user) => self
                .login_limiter()
                .forget_account(&[super::auth::password_limit_subject(&user)], address),
            // The password is set; an account deleted meanwhile has nothing to unlock.
            Err(error) if error.is_not_found() => {}
            // The password is set: what is left of the lock ends on its own.
            Err(error) => tracing::warn!(%error, "the account's sign-in lock was not ended"),
        }
        Ok(())
    }
}

/// Who asked for a reset link: the server's operator, whose act each organization of
/// the user records, or the person by mail, which is no one's act on them.
#[derive(Debug, Clone, Copy)]
enum Asked<'a> {
    ByOperator(Option<&'a fvoci_store::NewOperatorAudit<'a>>),
    /// To the address `to`, which was the account's when the mail was asked for, by
    /// the message `mail`, which a password set meanwhile withdrew.
    ByMail {
        to: &'a str,
        mail: &'a str,
    },
}

/// The payload of a message whose language is all it is written of beyond its account.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct InLanguage {
    /// The tag of the language it is written in.
    pub(super) language: String,
}

impl InLanguage {
    /// The language it is written in; English if the tag names none the mail is in.
    pub(super) fn language(&self) -> Language {
        Language::first_of([Language::written_in(&self.language)])
    }
}
