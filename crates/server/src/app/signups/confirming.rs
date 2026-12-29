//! A signup confirmed: by the link of its mail, or by an operator, into the organization it
//! founds, the one it is invited to, or its own space alone.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{Session, new_id};
use fvoci_store::{
    Accepted, Confirmed, InvitedConfirmation, NewOperatorAudit, Proof, Signup, SignupStart,
    Started, StoreError,
};

use super::{ConfirmedSignup, Registrant, SignupMarker, password_required};
use crate::app::auth::{PasswordHolder, account_error, incorrect_login};
use crate::app::{App, Device};
use crate::auth::limiter::{LimitSubject, RetryAfter};
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::collab::AccessScope;
use crate::error::AppError;

impl App {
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
        if operator_audit.is_none()
            && matches!(
                signup.start,
                SignupStart::Organization(_) | SignupStart::Alone
            )
        {
            self.enforce_signup_valve(&signup.email).await?;
        }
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
        for _ in 0..crate::app::invitations::ATTEMPTS {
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
