//! Registrations that wait for their address to be confirmed (`email_verification`):
//! the link mailed to the address makes the account, starts what the registration
//! starts and signs its person in. Until then there is no account.
//!
//! Only who registered finishes it: the browser the registration was made from, which
//! keeps a secret of it in a cookie ([`SignupMarker`]), or whoever knows the password it
//! was made with. The mailbox alone confirms nothing, so that nobody is signed in to
//! an account whose password somebody else chose.

mod confirming;

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{ContainerKind, MailKind, Registration, User, new_id};
use fvoci_store::{
    ClaimedMail, Confirmed, MailPayload, MailRenewal, NewMail, SIGNUP_LIFETIME_MILLIS, ServerFence,
    Signup, SignupLookup, SignupStart, Started,
};
use serde::{Deserialize, Serialize};
use tracing::Instrument as _;

use super::App;
use super::auth::account_error;
use super::language::Language;
use super::mail::{Content, Letter, Mailer, Reservation, SecretLink, SecretPage, Written};
use crate::auth::limiter::RetryAfter;
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, Reason};

impl App {
    /// Whether a registration opens nothing until the link mailed to its address
    /// confirms it (`email_verification`).
    #[must_use]
    pub fn verifies_email(&self) -> bool {
        self.config().mail.email_verification
    }

    /// Stores a pending email-verification registration and queues its confirmation mail.
    ///
    /// # Errors
    ///
    /// Returns `403` when blocked by the signup valve, `409` on taken email/username,
    /// `429` when rate-limited, or store errors.
    pub async fn sign_up_to_confirm(
        &self,
        request: &Registration,
        browser: Option<&str>,
        address: Option<IpAddr>,
    ) -> Result<SignupMarker, AppError> {
        self.enforce_signup_valve(request.account().email()).await?;
        let _attempt = self.admit_registration(address)?;
        let start = if let Some(name) = request.organization() {
            SignupStart::Organization(name.to_owned())
        } else {
            self.require_organization_of_first(request).await?;
            SignupStart::Alone
        };
        let replacing = self.replaced_by(browser);
        let replacing = replacing.as_deref();
        let user = self.new_account(request.account(), replacing).await?;
        let skip_handle = request.account().skipped_handle();
        let now = now_millis();
        let marker = SignupMarker::new();
        let mut signup = waiting(&user, request.language(), start, &marker, now);
        // Its link's message is queued with it.
        let confirmation = self.confirmation(&signup, None)?;
        if let Err(error) = self
            .store()
            .create_signup(
                &mut signup,
                replacing,
                now,
                skip_handle.as_deref(),
                confirmation
                    .as_ref()
                    .map(|confirmation| confirmation.mail(now)),
            )
            .await
        {
            if let Some(reservation) = confirmation.as_ref().and_then(Confirmation::reservation) {
                self.inner
                    .mail
                    .give_back_verification(&signup.email, reservation);
            }
            return Err(account_error(error));
        }
        tracing::info!(signup_id = %signup.id, "a registration waits for its address");
        if confirmation.is_some() {
            self.wake_mail();
        }
        Ok(marker)
    }

    /// The digest of the marker of the registration that a new one from the browser
    /// of `browser` (the secret of its cookie) replaces; none where the server asks no
    /// registration to wait, and makes no marker.
    pub(super) fn replaced_by(&self, browser: Option<&str>) -> Option<String> {
        browser.filter(|_| self.verifies_email()).map(token_digest)
    }

    /// The registration of `user`, an account asked for by the link `invitation_id` from
    /// a screen in `language`, to be stored as that link's (`reserve_invitation`) with
    /// the message of its link, none once the address's hour is used up; and the
    /// marker of the browser it waits in. The registrations that ended go first: they
    /// hold no name, but their rows do.
    pub(super) async fn signup_by_link(
        &self,
        user: &User,
        invitation_id: &str,
        language: &str,
        now: i64,
    ) -> Result<(Signup, SignupMarker, Option<Confirmation>), AppError> {
        self.store().remove_ended_signups(now).await?;
        let start = SignupStart::Invitation {
            id: invitation_id.to_owned(),
            // The link's organization, which the store sets as it holds the link.
            org_id: String::new(),
        };
        let marker = SignupMarker::new();
        let signup = waiting(user, language, start, &marker, now);
        let confirmation = self.confirmation(&signup, None)?;
        Ok((signup, marker, confirmation))
    }

    /// Admits a request for a new confirmation link identically whether or not a
    /// registration has the address, and returns unstarted work: the HTTP
    /// adapter releases it only after handing off its response. Every resend counts in
    /// its own per-address hourly bucket (`mail_reset_per_account_hour`, apart from the
    /// registration's first link and address-change links) before looking up whether a
    /// registration waits: within the limit, an address with no registration takes the
    /// turn of the pace its link would; past it, further requests are answered the same
    /// and lock nothing. Requests are limited by where they come from (`address`), with
    /// the requests for a reset link. A registration made while `email_verification` was
    /// on still gets its link once it is off, while mail is sent.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `email` for a request that names no address, 404 where no
    /// mail is sent, and 429 for too many requests from `address`.
    pub fn prepare_signup_mail(
        &self,
        email: &str,
        language: &str,
        address: Option<IpAddr>,
    ) -> Result<impl Future<Output = ()> + Send + 'static + use<>, AppError> {
        let email = email.trim().to_owned();
        if email.is_empty() {
            return Err(
                AppError::bad_request("the email address of the registration is required")
                    .with_field("email"),
            );
        }
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
        }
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
            if !app.inner.mail.count_verification_resend(&email) {
                tracing::info!("confirmation resend dropped: the address's hourly limit");
                return;
            }
            match app.find_signup(SignupLookup::Email(&email)).await {
                Ok(Some(signup)) => app.mail_signup_link(&signup, requested).await,
                // As a link would be: given the turn of the pace, so that neither how
                // many are mailed nor how long the next message to anybody waits tells
                // that no registration waits for it.
                Ok(None) => app.inner.mail.pass(MailKind::EmailVerification).await,
                Err(error) => tracing::warn!(%error, "a confirmation link was not resent"),
            }
        }
        .in_current_span())
    }

    /// Removes the registrations that ended unconfirmed by `now` and the links that
    /// ended: their names and addresses are free again. For the housekeeping.
    ///
    /// # Errors
    ///
    /// Returns the store's error; nothing is removed then.
    pub async fn remove_ended_signups(&self, now: i64) -> Result<u64, AppError> {
        Ok(self.store().remove_ended_signups(now).await?)
    }

    /// Mails the registration a new link that confirms it: the link it had confirms
    /// nothing any more. The registration was written before, by another transaction:
    /// the message is queued alone, after the caller counted the resend's hourly limit.
    /// What became of it is logged, never told: the answer that started it is the same
    /// whatever it was.
    async fn mail_signup_link(&self, signup: &Signup, requested: Option<Language>) {
        let queued = match Self::confirmation_message(signup, requested) {
            Ok(confirmation) => self
                .store()
                .queue_mail(&[confirmation.mail(now_millis())])
                .await
                .map_err(AppError::from),
            Err(error) => Err(error),
        };
        match queued {
            Ok(_) => self.wake_mail(),
            Err(error) => tracing::warn!(%error, "confirmation mail was not queued"),
        }
    }

    /// The message that confirms the address of `signup`, in the registration's
    /// language if the mail is written in it, else in `requested`: `None` once the
    /// address had `mail_reset_per_account_hour` first confirmations / address changes
    /// within the hour.
    fn confirmation(
        &self,
        signup: &Signup,
        requested: Option<Language>,
    ) -> Result<Option<Confirmation>, AppError> {
        let Some(reservation) = self.inner.mail.count_verification(&signup.email) else {
            tracing::info!("confirmation mail dropped: the address's hourly limit");
            return Ok(None);
        };
        match Self::confirmation_message(signup, requested) {
            Ok(mut message) => {
                message.reservation = Some(reservation);
                Ok(Some(message))
            }
            Err(error) => {
                self.inner
                    .mail
                    .give_back_verification(&signup.email, reservation);
                Err(error)
            }
        }
    }

    /// Builds the confirmation message of `signup` without touching any hourly quota.
    fn confirmation_message(
        signup: &Signup,
        requested: Option<Language>,
    ) -> Result<Confirmation, AppError> {
        let language = Language::first_of([Language::written_in(&signup.language), requested]);
        let payload = Mailer::payload(&ConfirmationMail {
            signup_id: signup.id.clone(),
            language: language.tag().to_owned(),
        })?;
        Ok(Confirmation {
            id: new_id(),
            to: signup.email.clone(),
            payload,
            reservation: None,
        })
    }

    /// Writes the confirmation `mail` as its attempt comes, with a new link for its
    /// registration that ends the link of an attempt before; withdrawn once the
    /// registration was confirmed or ended, and once a confirmation queued after this one
    /// made the link: a stale attempt ends no link mailed after it.
    pub(super) async fn write_verification(
        &self,
        mail: &ClaimedMail,
        fence: &ServerFence,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<ConfirmationMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let token = new_secret();
        let username = match self
            .store()
            .renew_signup_link_for(
                fence,
                mail,
                &fields.signup_id,
                &token_digest(&token),
                now_millis(),
            )
            .await?
        {
            MailRenewal::Renewed(username) => username,
            MailRenewal::Withdrawn => return Ok(Written::Withdrawn),
            MailRenewal::NotHeld => return Ok(Written::NotHeld),
        };
        let link = SecretLink::new(
            self.settings().server_url(),
            SecretPage::VerifyEmail,
            &token,
        );
        let language = Language::first_of([Language::written_in(&fields.language)]);
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: Content::verification(&link, &username, language),
            },
            None,
        ))
    }
}

/// The secret of the browser a registration was made from, which its cookie keeps for
/// as long as the registration waits: no session, and nothing is reached by it. It
/// shows the browser to be the registrant's, where the link of the mail confirms the
/// registration at once. The store has its digest only.
#[derive(Clone)]
pub struct SignupMarker(String);

impl SignupMarker {
    /// How long a browser keeps one, in seconds: as long as its registration waits.
    pub const MAX_AGE_SECONDS: i64 = SIGNUP_LIFETIME_MILLIS / 1_000;

    /// A new one, of 256 random bits.
    pub(super) fn new() -> Self {
        Self(new_secret())
    }

    /// The secret, for the cookie.
    #[must_use]
    pub fn secret(&self) -> &str {
        &self.0
    }

    /// Whether `secret`, as a browser's cookie has it, is the one `signup` was made
    /// with. One made before browsers were told apart has none.
    fn is_of(secret: &str, signup: &Signup) -> bool {
        !signup.browser_hash.is_empty() && token_digest(secret) == signup.browser_hash
    }
}

impl std::fmt::Debug for SignupMarker {
    /// Leaves out the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignupMarker(..)")
    }
}

/// What whoever opens a confirmation link shows of being who registered.
#[derive(Clone, Copy)]
pub struct Registrant<'a> {
    /// The secret of the browser's cookie, if it has one.
    pub marker: Option<&'a str>,
    /// The password the registration was made with; empty for none given.
    pub password: &'a str,
}

impl std::fmt::Debug for Registrant<'_> {
    /// Leaves out the secret and the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registrant").finish_non_exhaustive()
    }
}

/// A confirmed registration, signed in.
pub struct ConfirmedSignup {
    /// The token of the new session.
    pub session_token: String,
    /// The account, and where it was let in.
    pub confirmed: Confirmed,
    /// For a guest's link: whether a board or a wiki let it in.
    pub container_kind: Option<ContainerKind>,
    /// Whether the browser was the one the registration was made from: its cookie has
    /// nothing left to show.
    pub made_here: bool,
}

impl ConfirmedSignup {
    /// Whether the account started an organization by registering: not one that came
    /// in by a link, and not one that registered without the name of an organization.
    #[must_use]
    pub fn started_organization(&self) -> bool {
        self.confirmed.start == Started::Organization
    }
}

impl std::fmt::Debug for ConfirmedSignup {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfirmedSignup")
            .field("confirmed", &self.confirmed)
            .field("made_here", &self.made_here)
            .finish_non_exhaustive()
    }
}

/// The refusal of a confirmation link opened in another browser than the registration
/// was made from, without the password it was made with.
fn password_required() -> AppError {
    AppError::forbidden("the password of the registration is required")
        .with_reason(Reason::PasswordRequired)
        .with_field("password")
}

/// The registration of `user`, made now from a screen in `language` of the browser of
/// `marker`, to start `start`.
fn waiting(
    user: &User,
    language: &str,
    start: SignupStart,
    marker: &SignupMarker,
    now: i64,
) -> Signup {
    Signup {
        id: user.id.clone(),
        username: user.username.clone(),
        email: user.email.clone(),
        custom_name: user.name.custom_name.clone(),
        password_hash: user.password_hash.clone(),
        language: Language::written_in(language)
            .map_or_default(Language::tag)
            .to_owned(),
        start,
        browser_hash: token_digest(marker.secret()),
        created_at: now,
        expires_at: now.saturating_add(SIGNUP_LIFETIME_MILLIS),
        terms_version: user.terms_version.clone(),
        privacy_version: user.privacy_version.clone(),
        consented_at: user
            .age_confirmed_at
            .or(user.terms_accepted_at)
            .or(user.privacy_accepted_at),
        age_confirmed: user.age_confirmed_at.is_some(),
    }
}

/// The payload of the message that confirms a registration's address.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmationMail {
    signup_id: String,
    language: String,
}

/// A confirmation's message, to be queued.
pub(super) struct Confirmation {
    id: String,
    to: String,
    payload: MailPayload,
    reservation: Option<Reservation>,
}

impl Confirmation {
    /// The message, queued at `now`.
    pub(super) fn mail(&self, now: i64) -> NewMail<'_> {
        NewMail {
            id: &self.id,
            kind: MailKind::EmailVerification,
            recipient: &self.to,
            user_id: None,
            org_id: None,
            payload: &self.payload,
            now,
        }
    }

    /// The hourly quota reservation held for this confirmation, if any.
    pub(super) fn reservation(&self) -> Option<Reservation> {
        self.reservation
    }
}
