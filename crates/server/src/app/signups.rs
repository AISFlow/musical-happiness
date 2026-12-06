//! Registrations that wait for their address to be confirmed (`email_verification`):
//! the link mailed to the address makes the account, starts what the registration
//! starts and signs its person in. Until then there is no account.
//!
//! Only who registered finishes it: the browser the registration was made from, which
//! keeps a secret of it in a cookie ([`SignupMarker`]), or whoever knows the password it
//! was made with. The mailbox alone confirms nothing, so that nobody is signed in to
//! an account whose password somebody else chose.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{ContainerKind, MailKind, Registration, Session, User, new_id};
use fvoci_store::{
    Accepted, ClaimedMail, Confirmed, InvitedConfirmation, MailPayload, MailRenewal, NewMail,
    NewOperatorAudit, Proof, SIGNUP_LIFETIME_MILLIS, ServerFence, Signup, SignupLookup,
    SignupStart, Started, StoreError,
};
use serde::{Deserialize, Serialize};
use tracing::Instrument as _;

use super::auth::{PasswordHolder, account_error, incorrect_login};
use super::language::Language;
use super::mail::{Content, Letter, Mailer, Reservation, SecretLink, SecretPage, Written};
use super::{App, Device};
use crate::auth::limiter::{LimitSubject, RetryAfter};
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::collab::AccessScope;
use crate::error::{AppError, Reason};

impl App {
    /// Whether a registration opens nothing until the link mailed to its address
    /// confirms it (`email_verification`).
    #[must_use]
    pub fn verifies_email(&self) -> bool {
        self.config().mail.email_verification
    }

    /// Stores the registration of somebody who signs up, to be confirmed by the link
    /// mailed to its address, and mails that link in the background, in the language of
    /// the screen it came from: nothing is made of it until then. Returns the marker of
    /// the browser it was made from, for its cookie.
    ///
    /// `browser` is the secret of the cookie the browser has already, of a
    /// registration it made before that waits still: this one replaces it, in one
    /// transaction, so that whoever mistyped an address registers again at once under
    /// the same name. Its name and address are free for this one, and the use it took
    /// of a link is given back. A registration that is refused replaces nothing.
    ///
    /// # Errors
    ///
    /// As [`App::sign_up`]: a name or an address that an account or another
    /// registration holds is the same conflict.
    pub async fn sign_up_to_confirm(
        &self,
        request: &Registration,
        browser: Option<&str>,
        address: Option<IpAddr>,
    ) -> Result<SignupMarker, AppError> {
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
            Ok(()) => self.wake_mail(),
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

    /// Confirms the registration of the link `token` is of, for `registrant`: makes its
    /// account, starts its organization, and signs it in. The link alone confirms
    /// nothing: the browser the registration was made from finishes it at once, and any
    /// other only with the password it was made with, which is counted against the
    /// registration's user name and the address as a login's is. A registrant who is
    /// refused leaves the link as it was. Returns the token of the new session and
    /// where the account was let in. The welcome board is made as the registration's
    /// language says, with the days of the time zone `device` says it is in (the
    /// registration holds no time zone: the device that confirms it is the one asked).
    ///
    /// # Errors
    ///
    /// Returns 400 naming `token` for a link that confirms nothing (none, ended, used,
    /// or replaced by a newer one); for a link that does, 403 (`password_required`) from
    /// another browser without a password, the 401 of a login for a wrong one, and 429
    /// for too many wrong ones; 403 (`invitation_required`) if the server takes one
    /// organization and it has its first user now, which removes the registration;
    /// 429 for too many attempts from `address`; or the store's error.
    pub async fn confirm_signup(
        &self,
        token: &str,
        registrant: Registrant<'_>,
        user_agent: &str,
        address: Option<IpAddr>,
        device: &Device,
    ) -> Result<ConfirmedSignup, AppError> {
        let turn = self.admit_registration(address)?;
        let digest = token_digest(token);
        let proof = Proof::Link(&digest);
        let link_refused = || {
            AppError::bad_request("the confirmation link is invalid or expired").with_field("token")
        };
        let signup = self
            .store()
            .signup_of(proof, now_millis())
            .await?
            .ok_or_else(link_refused)?;
        let made_here = registrant
            .marker
            .is_some_and(|secret| SignupMarker::is_of(secret, &signup));
        // Nothing of the registration is touched before its registrant is known: what
        // confirming finds (a link that lets nobody in, a server that has its first
        // user) removes it.
        if made_here {
            // Nothing is tried at a password: another from the address waits no
            // longer, and not for the welcome board of this one.
            drop(turn);
        } else {
            if registrant.password.is_empty() {
                return Err(password_required());
            }
            // The same turn of the address, now an attempt at the password of the
            // registration's address, as a login's is.
            let attempt = turn
                .at_account(LimitSubject::Email(&signup.email), Instant::now())
                .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
            let holder = PasswordHolder {
                limit_subject: LimitSubject::Email(&signup.email),
                password_hash: &signup.password_hash,
                locked: false,
            };
            if !self
                .is_password_of(holder, registrant.password, attempt)
                .await?
            {
                tracing::debug!(signup_id = %signup.id, "invalid password for a registration");
                return Err(incorrect_login());
            }
        }
        // Read again: checking a password takes a while, and a link that ended
        // meanwhile confirms nothing.
        let confirmed = self
            .confirm(&signup, proof, device, now_millis(), None)
            .await?
            .ok_or_else(link_refused)?;
        let session_token = new_secret();
        let now = now_millis();
        let session = Session {
            id: new_id(),
            user_id: confirmed.user.id.clone(),
            created_at: now,
            expires_at: now.saturating_add(self.config().session_max_millis()),
            user_agent: user_agent.to_owned(),
            ..Session::default()
        };
        let stored = self
            .store()
            .create_session(
                &session,
                &token_digest(&session_token),
                &confirmed.user.password_hash,
            )
            .await
            .map_err(|error| AppError::from(error).context("unable to create session"))?;
        if !stored {
            // The password was set anew in the instant since: the account is there.
            return Err(AppError::conflict(
                "the account was changed in the meantime; sign in",
            ));
        }
        let container_kind = self
            .kind_of_admitted_in(&confirmed.org_id, confirmed.container_id.as_deref())
            .await?;
        Ok(ConfirmedSignup {
            session_token,
            confirmed,
            container_kind,
            made_here,
        })
    }

    /// Confirms the registration with the user name `username`, in any letter case, on
    /// the word of the server's operator (the administration socket), for a person whose
    /// mail does not arrive: as its link would, but signing nobody in. A registration
    /// made by a link for members is recorded as the operator's in the organization it
    /// joins; one of its own starts its organization only now, and a guest is no member
    /// of the organization, so neither is recorded. `operator_audit`, about the
    /// account, is committed in the same transaction. Returns the account's identifier.
    ///
    /// # Errors
    ///
    /// Returns 404 if no registration that waits has the name, the 404 of
    /// [`App::accept_invitation`] if its link lets nobody in any more (and the
    /// registration is removed), and as [`App::confirm_signup`] otherwise.
    pub(crate) async fn confirm_signup_by_operator(
        &self,
        username: &str,
        operator_audit: &NewOperatorAudit<'_>,
    ) -> Result<String, AppError> {
        let proof = Proof::Operator(username);
        let now = now_millis();
        let gone = || AppError::not_found("registration");
        let signup = self.store().signup_of(proof, now).await?.ok_or_else(gone)?;
        let confirmed = self
            .confirm(
                &signup,
                proof,
                &Device::default(),
                now,
                Some(operator_audit),
            )
            .await?
            .ok_or_else(gone)?;
        Ok(confirmed.user.id)
    }

    /// Confirms a pending registration bound directly to its exact `signup_id` inside the
    /// consuming transaction, committing `operator_audit` (with `subject_user_id` bound
    /// to the created account ID) atomically. Returns `Ok(None)` if no live pending signup
    /// has `signup_id`.
    ///
    /// # Errors
    ///
    /// Returns invitation/account confirmation errors or a store error.
    pub(crate) async fn confirm_signup_by_operator_id(
        &self,
        signup_id: &str,
        now: i64,
        operator_audit: &NewOperatorAudit<'_>,
    ) -> Result<Option<String>, AppError> {
        let proof = Proof::OperatorSignupId(signup_id);
        let Some(signup) = self.store().signup_of(proof, now).await? else {
            return Ok(None);
        };
        let confirmed = self
            .confirm(
                &signup,
                proof,
                &Device::default(),
                now,
                Some(operator_audit),
            )
            .await?;
        Ok(confirmed.map(|c| c.user.id))
    }

    /// Confirms `signup`, which `proof` names at `now`: starts its organization, or
    /// lets its account in by the link it was made by. `None` if it is gone meanwhile.
    async fn confirm(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        device: &Device,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, AppError> {
        let confirmed = match &signup.start {
            SignupStart::Organization(_) => {
                self.confirm_founding(signup, proof, now, operator_audit)
                    .await?
            }
            SignupStart::Alone => {
                self.confirm_alone(signup, proof, now, operator_audit)
                    .await?
            }
            SignupStart::Invitation { id, org_id } => {
                self.confirm_invited(signup, proof, (id, org_id), now, operator_audit)
                    .await?
            }
        };
        if let Some(confirmed) = &confirmed {
            self.metrics().registered();
            tracing::info!(
                user_id = %confirmed.user.id,
                workspace_id = %confirmed.workspace_id,
                first = confirmed.user.is_admin,
                "a registration was confirmed"
            );
            // Written in the language the registration was made in, and nothing the
            // device of the confirming request asks for.
            let device = Device {
                accept_language: (!signup.language.is_empty()).then(|| signup.language.clone()),
                time_zone: device.time_zone.clone(),
            };
            match confirmed.start {
                Started::Organization => {
                    self.welcome_workspace_in(
                        &confirmed.org_id,
                        &confirmed.user.id,
                        &confirmed.workspace_id,
                        fvoci_model::OrgKind::Shared,
                        &device,
                    )
                    .await;
                    if let Ok(workspaces) = self
                        .store()
                        .workspaces_of_user(
                            &confirmed.user.id,
                            fvoci_store::Making::with_password(),
                        )
                        .await
                    {
                        for ws in workspaces {
                            if ws.kind == fvoci_model::OrgKind::Personal {
                                self.welcome_workspace_in(
                                    &ws.org_id,
                                    &confirmed.user.id,
                                    &ws.id,
                                    fvoci_model::OrgKind::Personal,
                                    &device,
                                )
                                .await;
                            }
                        }
                    }
                }
                Started::Alone => {
                    self.welcome_workspace_in(
                        &confirmed.org_id,
                        &confirmed.user.id,
                        &confirmed.workspace_id,
                        fvoci_model::OrgKind::Personal,
                        &device,
                    )
                    .await;
                }
                Started::Invited if confirmed.container_id.is_none() => {
                    self.welcome_member_in(
                        &confirmed.org_id,
                        &confirmed.user.id,
                        &confirmed.workspace_id,
                        &device,
                    )
                    .await;
                }
                Started::Invited => {}
            }
        }
        Ok(confirmed)
    }

    /// Confirms a registration of its own, starting its organization as the first of the
    /// server's, or a new one where the server takes several.
    async fn confirm_founding(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, AppError> {
        let store = self.store();
        let one_organization = !self.settings().takes_several_organizations();
        let policy = if one_organization {
            fvoci_store::FoundingPolicy::FirstOnly
        } else {
            fvoci_store::FoundingPolicy::FirstOrNew
        };
        let confirmed = store
            .confirm_signup_with_policy(signup, proof, policy, now, operator_audit)
            .await;
        if matches!(confirmed, Err(StoreError::NotFirstUser)) && one_organization {
            // Nobody else gets in without an invitation now: the registration is of
            // no use, and its name and address are free again. A link of none
            // confirms nothing, as anywhere.
            if !store.discard_signup(proof, now).await? {
                return Ok(None);
            }
            return Err(AppError::invitation_required());
        }
        if one_organization
            && confirmed
                .as_ref()
                .is_ok_and(|found| found.as_ref().is_some_and(|c| c.user.is_admin))
        {
            // The first user is in: no other registration of its own can start anything
            // on this server, and their names and addresses are free for invitations.
            let removed = store.remove_founding_signups().await?;
            if removed > 0 {
                tracing::info!(
                    removed,
                    "registrations that could start nothing were removed"
                );
            }
        }
        confirmed.map_err(account_error)
    }

    /// Confirms a registration of its own that starts no organization: its account
    /// and the account's own space. Not on a server that takes one organization, where
    /// who is not its first user gets in by an invitation: the registration is
    /// removed, as one that would start a second organization there is.
    async fn confirm_alone(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, AppError> {
        let store = self.store();
        if !self.settings().takes_several_organizations() {
            if !store.discard_signup(proof, now).await? {
                return Ok(None);
            }
            return Err(AppError::invitation_required());
        }
        store
            .confirm_signup_alone(signup, proof, now, operator_audit)
            .await
            .map_err(account_error)
    }

    /// Confirms a registration made by the link `link` (its identifier and its
    /// organization's), letting its account in as an acceptance would.
    ///
    /// # Errors
    ///
    /// Returns 404 (`invitation_unavailable`) if the link lets nobody in any more: the
    /// registration is removed, and its use of the link given back.
    async fn confirm_invited(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        (link_id, org_id): (&str, &str),
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, AppError> {
        let Some(app) = self.enter_org_for_sign_in(org_id) else {
            return Err(AppError::internal(
                "the organization of a registration as the store has it is no identifier",
            ));
        };
        for _ in 0..super::invitations::ATTEMPTS {
            let found = app.maker_of_link(link_id).await?;
            let inviter = found
                .as_ref()
                .map(|(invitation, maker)| maker.inviter(&invitation.created_by));
            let outcome = app
                .store()
                .confirm_invited_signup(signup, proof, inviter, now, operator_audit)
                .await
                .map_err(account_error)?;
            match outcome {
                InvitedConfirmation::Confirmed(confirmed) => {
                    let accepted = Accepted {
                        user_id: confirmed.user.id.clone(),
                        workspace_id: confirmed.workspace_id.clone(),
                        container_id: confirmed.container_id.clone(),
                        used: true,
                    };
                    app.collab()
                        .recheck_access(
                            &app,
                            AccessScope::workspace(&accepted.workspace_id)
                                .of_user(&accepted.user_id),
                        )
                        .await;
                    app.announce_admission(&accepted).await;
                    return Ok(Some(*confirmed));
                }
                InvitedConfirmation::Unavailable => {
                    return Err(AppError::invitation_unavailable());
                }
                InvitedConfirmation::Gone => return Ok(None),
                // Whether the maker may still invite is asked again, of what they are now.
                InvitedConfirmation::InviterChanged => {}
            }
        }
        // Changed every time: as good as no link for now, but the registration stays,
        // to be confirmed again once its maker holds still.
        Err(AppError::invitation_unavailable())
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
