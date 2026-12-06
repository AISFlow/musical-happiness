//! An account changes its email address: asked for with the account's password, and
//! made by the link mailed to the new address, or at once where the server sends no
//! mail and so confirms no address; and the link mailed to the address before gives it
//! back.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{MailKind, Me, Session, new_id};
use fvoci_store::{ClaimedMail, MailDraft, MailPayload, MailRenewal, NewMail, ServerFence};
use serde::{Deserialize, Serialize};
use tracing::Instrument as _;

use super::App;
use super::auth::{WrongPassword, account_error};
use super::language::Language;
use super::mail::{Content, Letter, Mailer, Reservation, SecretLink, SecretPage, Written};
use super::password_reset::InLanguage;
use crate::auth::limiter::RetryAfter;
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, Reason};

/// How the password of a change of address is refused.
const WRONG: WrongPassword = WrongPassword {
    words: "the password is wrong",
    field: "password",
};

/// A change of address an account waits for, as its mail is queued.
struct Waiting {
    user_id: String,
    /// The address that is to be confirmed.
    email: String,
}

/// A prepared email-change message together with its reserved hourly quota slots.
struct PreparedEmailChangeMail {
    id: String,
    payload: MailPayload,
    account: Reservation,
    address: Reservation,
}

impl Waiting {
    /// The message `id` of its link, written from `payload`.
    fn mail<'a>(&'a self, id: &'a str, payload: &'a MailPayload) -> NewMail<'a> {
        NewMail {
            id,
            kind: MailKind::EmailChange,
            recipient: &self.email,
            user_id: Some(&self.user_id),
            org_id: None,
            payload,
            now: now_millis(),
        }
    }
}

impl App {
    /// The user of a session as their own account is answered to them: with the
    /// address it has, and the one it waits to have confirmed.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if there is no such user, and the store's error.
    pub async fn me(&self, user_id: &str) -> Result<Me, AppError> {
        let user = self.user(user_id).await?;
        let waits_for = self.store().email_change_of(user_id, now_millis()).await?;
        Ok(Me::of(user, waits_for))
    }

    /// Asks for the address of the account of `session` to become `email`, for whoever
    /// knows the account's `password`. Where the server sends mail, the account waits
    /// from then on, in place of what it waited for, and the message of the link that
    /// makes the change is queued with it, unless the account's hour or the address's
    /// is used up. Nothing here asks whether somebody has the address: the drain does,
    /// as it writes the message, so that the answer and its timing are the same
    /// whether or not somebody has it. Where the server sends no mail, the address is
    /// changed here.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `email` for what is no address or is the account's already,
    /// 409 (`password_not_set`) for an account without a password, 429 for too many
    /// requests from `address`, 400 (`invalid_credentials`) for a wrong password or 429
    /// once too many were tried, 409 if the password was changed meanwhile, and, only
    /// where no mail is sent, 409 (`email_taken`) for an address that is another
    /// account's.
    pub async fn ask_email_change(
        &self,
        session: &Session,
        email: &str,
        password: &str,
        language: &str,
        address: Option<IpAddr>,
    ) -> Result<(), AppError> {
        let email = email.trim();
        if !fvoci_model::is_email_valid(email) {
            return Err(
                AppError::bad_request("a valid email address is required").with_field("email")
            );
        }
        let user = self.store().get_user_by_id(&session.user_id).await?;
        if user.password_hash.is_empty() {
            return Err(
                AppError::conflict("the account has no password to confirm this with")
                    .with_reason(Reason::PasswordNotSet),
            );
        }
        if email.to_lowercase() == user.email.to_lowercase() {
            return Err(
                AppError::bad_request("the address is the account's already").with_field("email"),
            );
        }
        let _request = self
            .inner
            .reset_limiter
            .admit_from_address(address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        self.confirm_password(&user, password, WRONG, address)
            .await?;
        let changed_meanwhile =
            || AppError::conflict("the account was changed in the meantime; try again");
        let now = now_millis();
        if !self.config().mail_enabled() {
            let changed = self
                .store()
                .change_email_now(&user.id, &user.password_hash, email, now)
                .await
                .map_err(account_error)?
                .ok_or_else(changed_meanwhile)?;
            // Without mail the address before is told nothing, and no link gives it back.
            self.broadcast_person_change_in_background(changed.user_id);
            return Ok(());
        }
        let waiting = Waiting {
            user_id: user.id,
            email: email.to_owned(),
        };
        let message = self
            .email_change_message(&waiting, Language::written_in(language))
            .await?;
        let asked = {
            let mail = message.as_ref().map(|m| waiting.mail(&m.id, &m.payload));
            self.store()
                .ask_email_change(
                    &waiting.user_id,
                    &user.password_hash,
                    email,
                    now,
                    mail.as_ref(),
                )
                .await
        };
        if !matches!(asked, Ok(true))
            && let Some(prepared) = &message
        {
            self.give_back_email_change_quota(&waiting, prepared);
        }
        if !asked? {
            return Err(changed_meanwhile());
        }
        if message.is_some() {
            self.wake_mail();
        }
        Ok(())
    }

    /// Prepares a new mail of the link for the change the account of `session` waits
    /// for; the link of the mail before confirms nothing once this one is written. The
    /// returned work, which counts the hours and queues the message, runs once the
    /// answer is handed off.
    ///
    /// # Errors
    ///
    /// Returns 404 on a server that sends no mail and for an account that waits for
    /// no address, and 429 for too many requests from `address`.
    pub async fn prepare_email_change_mail(
        &self,
        session: &Session,
        language: &str,
        address: Option<IpAddr>,
    ) -> Result<impl Future<Output = ()> + Send + 'static + use<>, AppError> {
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
        }
        let _request = self
            .inner
            .reset_limiter
            .admit_from_address(address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        let user = self.store().get_user_by_id(&session.user_id).await?;
        let email = self
            .store()
            .email_change_of(&user.id, now_millis())
            .await?
            .ok_or_else(|| AppError::not_found("change of address"))?;
        let waiting = Waiting {
            user_id: user.id,
            email,
        };
        let (app, requested) = (self.clone(), Language::written_in(language));
        // HTTP releases the work after the request's span has closed: it goes on in it,
        // so that its lines, and the message it queues, name the request.
        Ok(async move {
            app.mail_email_change(&waiting, requested).await;
        }
        .in_current_span())
    }

    /// Ends what the account of `session` waits for: the link that was mailed confirms
    /// nothing any more. Nothing to end is no error.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn cancel_email_change(&self, session: &Session) -> Result<(), AppError> {
        self.store().cancel_email_change(&session.user_id).await?;
        Ok(())
    }

    /// Makes the address a link was mailed to the address of its account, for whoever
    /// holds the link's `token`: nobody is signed in by it. The account's reset links
    /// end, and the address it had is told that it is the account's no more, with the
    /// link that gives it back ([`App::revert_email_change`]).
    ///
    /// # Errors
    ///
    /// Returns 429 for too many requests from `address`, and 400 naming `token` for a
    /// link that changes nothing: unknown, used, replaced, cancelled or ended, of an
    /// account that is not in use, or to an address somebody took meanwhile (that link
    /// is left as it is, and changes the address once nobody has it). Which of them it
    /// was is not said.
    pub async fn confirm_email_change(
        &self,
        token: &str,
        address: Option<IpAddr>,
    ) -> Result<(), AppError> {
        let _attempt = self.admit_registration(address)?;
        let invalid = || {
            AppError::bad_request("the confirmation link is invalid or expired").with_field("token")
        };
        // The notice that carries the link back is queued with the change, or the
        // change is not made: the link has no other way to its address.
        let revert = new_secret();
        let notice = self.notice(Some(&revert))?;
        let changed = match self
            .store()
            .confirm_email_change(
                &token_digest(token),
                &token_digest(&revert),
                now_millis(),
                notice.as_ref().map(Notice::draft),
            )
            .await
        {
            Ok(changed) => changed.ok_or_else(invalid)?,
            // Taken by a registration or an account made at the same moment.
            Err(fvoci_store::StoreError::Conflict(_)) => return Err(invalid()),
            Err(error) => return Err(error.into()),
        };
        self.broadcast_person_change_in_background(changed.user_id.clone());
        if notice.is_some() && !changed.old_email.is_empty() {
            self.wake_mail();
        }
        Ok(())
    }

    /// The notice of a change of an account's address, carrying `revert`, the secret of
    /// the link that gives the address back, sealed for the message: `None` where no
    /// mail is sent.
    fn notice(&self, revert: Option<&str>) -> Result<Option<Notice>, AppError> {
        if !self.config().mail_enabled() {
            return Ok(None);
        }
        let id = new_id();
        let payload = Mailer::payload(&NoticeMail {
            revert: revert.map(|revert| self.inner.mail.seal(revert, &id)),
        })?;
        Ok(Some(Notice { id, payload }))
    }

    /// Gives the account of the link `token` the address the link was mailed to back,
    /// for whoever holds it: nobody is signed in by it. The account's sessions end and
    /// their connections close, and its password is taken nowhere until it is set
    /// anew ([`fvoci_store::Store::revert_email_change`] says what else goes). The
    /// address it had until then is told. Returns the address the account has again,
    /// or none where somebody else had it by now and the account's address was cleared.
    ///
    /// # Errors
    ///
    /// Returns 429 for too many requests from `address`, and 400 naming `token` for a
    /// link that changes nothing: unknown, used, ended, or of an account whose erasing
    /// began. Which of them it was is not said.
    pub async fn revert_email_change(
        &self,
        token: &str,
        address: Option<IpAddr>,
    ) -> Result<Option<String>, AppError> {
        let _attempt = self.admit_registration(address)?;
        let notice = self.notice(None)?;
        let fvoci_store::EmailRevert { reverted, ended } = self
            .store()
            .revert_email_change(
                &token_digest(token),
                now_millis(),
                notice.as_ref().map(Notice::draft),
            )
            .await?
            .ok_or_else(|| {
                AppError::bad_request("the link is invalid or expired").with_field("token")
            })?;
        self.ws().close(ended.into_scope());
        tracing::info!(
            user_id = %reverted.user_id,
            restored = reverted.restored.is_some(),
            unlinked_identities = reverted.unlinked_identities,
            "a link gave an account the address it had back"
        );
        self.broadcast_person_change_in_background(reverted.user_id.clone());
        if notice.is_some() && reverted.is_told() {
            self.wake_mail();
        }
        Ok(reverted.restored)
    }

    /// The language of a mail to the account: the one of its settings if the mail is
    /// written in it, or else `requested`, or else English.
    async fn mail_language(&self, user_id: &str, requested: Option<Language>) -> Language {
        let own = match self.user_settings(user_id).await {
            Ok(settings) => Language::written_in(settings.language.as_str()),
            Err(error) => {
                tracing::warn!(%error, "the language of an account's mail could not be read");
                None
            }
        };
        Language::first_of([own, requested])
    }

    /// Mails the link that confirms the change the account waits for to its new
    /// address again. What became of it is logged, never told.
    async fn mail_email_change(&self, waiting: &Waiting, requested: Option<Language>) {
        let queued = async {
            let Some(prepared) = self.email_change_message(waiting, requested).await? else {
                return Ok(false);
            };
            if let Err(error) = self
                .store()
                .queue_mail(&[waiting.mail(&prepared.id, &prepared.payload)])
                .await
            {
                self.give_back_email_change_quota(waiting, &prepared);
                return Err(error.into());
            }
            Ok::<_, AppError>(true)
        };
        match queued.await {
            Ok(true) => self.wake_mail(),
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "the link of a change of address was not mailed"),
        }
    }

    /// Refunds the account and address hourly quota slots held by `prepared`.
    fn give_back_email_change_quota(&self, waiting: &Waiting, prepared: &PreparedEmailChangeMail) {
        self.inner
            .mail
            .give_back_email_change(&waiting.user_id, prepared.account);
        self.inner
            .mail
            .give_back_verification(&waiting.email, prepared.address);
    }

    /// The identifier, payload, and quota reservations of a message of the link of
    /// `waiting`, in the account's language: none once the account's hour or the
    /// address's is used up. Every asking is one of both hours, before anything is
    /// known of the address.
    async fn email_change_message(
        &self,
        waiting: &Waiting,
        requested: Option<Language>,
    ) -> Result<Option<PreparedEmailChangeMail>, AppError> {
        let Some(account) = self.inner.mail.count_email_change(&waiting.user_id) else {
            tracing::info!("address change mail dropped: the account's hourly limit");
            return Ok(None);
        };
        let Some(address) = self.inner.mail.count_verification(&waiting.email) else {
            tracing::info!("address change mail dropped: the address's hourly limit");
            return Ok(None);
        };
        let language = self.mail_language(&waiting.user_id, requested).await;
        let payload = match Mailer::payload(&InLanguage {
            language: language.tag().to_owned(),
        }) {
            Ok(payload) => payload,
            Err(error) => {
                self.inner
                    .mail
                    .give_back_email_change(&waiting.user_id, account);
                self.inner
                    .mail
                    .give_back_verification(&waiting.email, address);
                return Err(error);
            }
        };
        Ok(Some(PreparedEmailChangeMail {
            id: new_id(),
            payload,
            account,
            address,
        }))
    }

    /// Writes the message `mail` of the link that confirms a change of address as its
    /// attempt comes, with a new link that ends the link of an attempt before; withdrawn
    /// once the account waits for another address, or for none, or a message queued
    /// after this one made the link (a stale attempt ends no link mailed after it), and
    /// while somebody has the address: the account goes on waiting, and as the attempt
    /// took its turn of the pace, the mail anybody gets afterwards, and when, tells
    /// nothing either.
    pub(super) async fn write_email_change(
        &self,
        mail: &ClaimedMail,
        fence: &ServerFence,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<InLanguage>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Withdrawn);
        };
        let Some(username) = self.username_of(user_id).await? else {
            return Ok(Written::Withdrawn);
        };
        if self
            .store()
            .email_is_held(&mail.recipient, user_id, now_millis())
            .await?
        {
            tracing::info!("no link mailed for a change of address: the address is held");
            return Ok(Written::Withdrawn);
        }
        let token = new_secret();
        match self
            .store()
            .renew_email_change_link_for(fence, mail, &token_digest(&token), now_millis())
            .await?
        {
            MailRenewal::Renewed(()) => {}
            MailRenewal::Withdrawn => return Ok(Written::Withdrawn),
            MailRenewal::NotHeld => return Ok(Written::NotHeld),
        }
        let link = SecretLink::new(
            self.settings().server_url(),
            SecretPage::ConfirmEmail,
            &token,
        );
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: Content::email_change(&link, &username, fields.language()),
            },
            None,
        ))
    }

    /// Writes the notice `mail` of a changed address, with the link back, or of an
    /// address given back, in the account's language. The change it tells of happened,
    /// and stays so: an account waiting to be deleted still receives it, and it is
    /// withdrawn only once the account is gone or out of use.
    pub(super) async fn write_email_notice(&self, mail: &ClaimedMail) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<NoticeMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Withdrawn);
        };
        let Some(username) = self.account_username_of(user_id).await? else {
            return Ok(Written::Withdrawn);
        };
        let language = self.mail_language(user_id, None).await;
        let content = match (mail.kind, fields.revert) {
            (MailKind::EmailChanged, Some(sealed)) => {
                let Ok(revert) = self.inner.mail.open(&sealed, &mail.id) else {
                    return Ok(Written::Unreadable);
                };
                let link = SecretLink::new(
                    self.settings().server_url(),
                    SecretPage::RevertEmail,
                    &revert,
                );
                Content::email_changed(&link, &username, language)
            }
            (MailKind::EmailReverted, None) => Content::email_reverted(&username, language),
            _ => return Ok(Written::Unreadable),
        };
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content,
            },
            None,
        ))
    }

    /// The login name of the active account `user_id`, if it is in use still.
    async fn username_of(&self, user_id: &str) -> Result<Option<String>, AppError> {
        match self.store().get_user_by_id(user_id).await {
            Ok(user) => Ok(Some(user.username)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The login name of the account `user_id`, if it is in use or waits to be deleted.
    async fn account_username_of(&self, user_id: &str) -> Result<Option<String>, AppError> {
        match self.store().account_by_id(user_id).await {
            Ok(user) => Ok(Some(user.username)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

/// The payload of a notice of an address: the secret of the link back, sealed, for
/// the notice of a change; none for that of an address given back.
#[derive(Debug, Serialize, Deserialize)]
struct NoticeMail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revert: Option<String>,
}

/// A notice of an address, to be queued with what it tells of.
struct Notice {
    id: String,
    payload: MailPayload,
}

impl Notice {
    fn draft(&self) -> MailDraft<'_> {
        MailDraft {
            id: &self.id,
            payload: &self.payload,
        }
    }
}
