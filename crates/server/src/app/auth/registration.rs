//! Account registration, initial bootstrap checks, and signup error mapping.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{
    CheckedAccount, PersonName, RegisterRequest, Registration, User, check_new_password_for,
    derive_handle_base, new_id,
};
use fvoci_store::{SignupLookup, StoreError, Taken};

use super::Lookup;
use crate::app::{App, Device};
use crate::auth::limiter::RetryAfter;
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

impl App {
    /// Returns how many users are registered, deleted ones not counted.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the count cannot be read.
    pub async fn registered_user_count(&self) -> Result<i64, AppError> {
        Ok(self.store().get_registered_user_count().await?)
    }

    /// Whether a registration can be taken at all: on a server that takes several
    /// organizations always, on one that takes one until it has its first user.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the instance cannot be read.
    pub async fn takes_registrations(&self) -> Result<bool, AppError> {
        Ok(
            self.settings().takes_several_organizations()
                || !self.store().is_bootstrapped().await?,
        )
    }

    /// Whether the server has had its first user: until then a registration names the
    /// organization it starts.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the instance cannot be read.
    pub async fn has_first_user(&self) -> Result<bool, AppError> {
        Ok(self.store().is_bootstrapped().await?)
    }

    /// Refuses a registration that names no organization on a server where one must
    /// be named: one that has no first user yet, who starts the server's own
    /// organization: 400 naming `organizationName` (`required`). Asked before anything
    /// of the registration costs a hash; the store asks again as it stores the account.
    pub(in crate::app) async fn require_organization_of_first(
        &self,
        request: &Registration,
    ) -> Result<(), AppError> {
        if request.organization().is_none() && !self.store().is_bootstrapped().await? {
            return Err(RegisterRequest::organization_required().into());
        }
        Ok(())
    }

    /// Makes the account of somebody who signs up, and the organization they start by
    /// it if the request names one, and returns the account: the user administers the
    /// organization and its first workspace, which both have the name of the request.
    /// The first user of the instance creates its first organization and administers
    /// the instance; everybody after starts a new organization, where the server
    /// takes several, or none: an account whose request names no organization has its
    /// own space and is in no organization.
    ///
    /// # Errors
    ///
    /// Returns a conflict error if the name or the email address is taken, in any letter
    /// case; a permission error (reason `invitation_required`) if the instance has its
    /// first user and takes one organization; 400 naming `organizationName` if the
    /// request names no organization and the instance has no first user; a 429 if
    /// there are too many registrations from the address; and the store's error if the
    /// user cannot be stored.
    pub async fn sign_up(
        &self,
        request: &Registration,
        address: Option<IpAddr>,
    ) -> Result<User, AppError> {
        self.sign_up_with_language(request, address, &Device::default())
            .await
    }

    /// [`App::sign_up`], passing `device`: its `Accept-Language` chooses the welcome
    /// board's language when the registration's language is empty or unsupported, and
    /// its time zone the day its dates are moved to, as a new account's settings leave
    /// the zone to the device.
    ///
    /// # Errors
    ///
    /// As [`App::sign_up`].
    pub async fn sign_up_with_language(
        &self,
        request: &Registration,
        address: Option<IpAddr>,
        device: &Device,
    ) -> Result<User, AppError> {
        self.enforce_signup_valve(request.account().email()).await?;
        let attempt = self.admit_registration(address)?;
        let device = device.written_to_in(
            crate::app::language::Language::written_in(request.language())
                .map(crate::app::language::Language::tag),
        );
        let Some(name) = request.organization() else {
            return self.sign_up_alone(request, &device, attempt).await;
        };
        let mut user = self.new_account(request.account(), None).await?;
        let skip_handle = request.account().skipped_handle();
        let policy = if self.settings().takes_several_organizations() {
            fvoci_store::FoundingPolicy::FirstOrNew
        } else {
            fvoci_store::FoundingPolicy::FirstOnly
        };
        match self
            .store()
            .sign_up_with_policy(&mut user, name, policy, skip_handle.as_deref())
            .await
        {
            Ok(workspace_id) => {
                drop(attempt);
                self.metrics().registered();
                tracing::info!(
                    user_id = %user.id,
                    workspace_id,
                    first = user.is_admin,
                    "a user signed up and started an organization"
                );
                if let Ok(workspaces) = self
                    .store()
                    .workspaces_of_user(&user.id, fvoci_store::Making::with_password())
                    .await
                {
                    for ws in workspaces {
                        if ws.id == workspace_id || ws.kind == fvoci_model::OrgKind::Personal {
                            self.welcome_workspace_in(
                                &ws.org_id, &user.id, &ws.id, ws.kind, &device,
                            )
                            .await;
                        }
                    }
                }
                Ok(user)
            }
            Err(error) => Err(account_error(error)),
        }
    }

    /// Makes the account of somebody who signs up without naming an organization: the
    /// account and its own space. Not on a server that takes one organization, where
    /// who is not its first user gets in by an invitation. `attempt` is the turn
    /// [`App::sign_up_with_language`] was given: one registration is counted once
    /// against where it comes from, and the turn is held until the user is stored.
    async fn sign_up_alone(
        &self,
        request: &Registration,
        device: &Device,
        attempt: crate::auth::limiter::Attempt,
    ) -> Result<User, AppError> {
        self.require_organization_of_first(request).await?;
        if !self.settings().takes_several_organizations() {
            return Err(AppError::invitation_required());
        }
        let mut user = self.new_account(request.account(), None).await?;
        let skip_handle = request.account().skipped_handle();
        let own_space = self
            .store()
            .sign_up_alone(&mut user, skip_handle.as_deref())
            .await
            .map_err(account_error)?;
        drop(attempt);
        self.metrics().registered();
        tracing::info!(user_id = %user.id, "a user signed up and started no organization");
        self.welcome_workspace_in(
            &own_space.org_id,
            &user.id,
            &own_space.workspace_id,
            fvoci_model::OrgKind::Personal,
            device,
        )
        .await;
        Ok(user)
    }

    /// Asks whether a registration from `address` may go ahead now, and holds its
    /// turn: of the registrations of an address, with an organization or by an invitation, one
    /// is under way at a time.
    pub(crate) fn admit_registration(
        &self,
        address: Option<IpAddr>,
    ) -> Result<crate::auth::limiter::Attempt, AppError> {
        self.login_limiter()
            .admit_registration(address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))
    }

    /// The account `account` asks for, not stored yet: under a new identifier, with
    /// the hash of its password. `replacing` is the digest of the
    /// marker of the registration this account replaces, whose name and address are
    /// its own to take again. An account that chose no handle has none yet (an empty
    /// `username`): the store gives it the first free one its address makes, as it
    /// stores it, which nobody is told is taken.
    ///
    /// # Errors
    ///
    /// Returns a conflict error if the handle it chose or the email address is taken, in
    /// any letter case, and a 429 if the server has too much password work to do.
    pub(crate) async fn new_account(
        &self,
        account: &CheckedAccount,
        replacing: Option<&str>,
    ) -> Result<User, AppError> {
        let made_handle = account
            .username()
            .is_none()
            .then(|| derive_handle_base(account.email()));
        let handle = account.username().or(made_handle.as_deref());
        check_new_password_for(account.password(), handle, Some(account.email()))?;
        // Asked first so that a taken name costs no hash. Two registrations at once
        // both pass these, and then the unique indexes decide: the same conflict.
        // A registration whose address is not confirmed yet holds its name and address
        // as an account does, and is told as one.
        let held_by_another = |signup: Option<fvoci_store::Signup>| {
            signup.is_some_and(|signup| Some(signup.browser_hash.as_str()) != replacing)
        };
        if let Some(chosen) = account.username()
            && (self
                .find_user_for_login(Lookup::Username(chosen))
                .await?
                .is_some()
                || held_by_another(self.find_signup(SignupLookup::Username(chosen)).await?))
        {
            return Err(username_taken());
        }
        // All three asked whatever each found, so that an address an account had and
        // may have back ([`fvoci_store::Store::email_is_held_for_revert`]) is refused
        // as one that an account or a registration has, after the same work.
        let kept = self
            .store()
            .email_is_held_for_revert(account.email(), now_millis())
            .await?;
        let had = self
            .find_user_for_login(Lookup::Email(account.email()))
            .await?
            .is_some();
        let registered = held_by_another(
            self.find_signup(SignupLookup::Email(account.email()))
                .await?,
        );
        if had || registered || kept {
            return Err(email_taken());
        }
        let policies = self.store().instance_policies().await?;
        let legal = self.settings().legal();
        let terms_required = legal.terms.is_some() || !policies.terms_version.is_empty();
        let privacy_required = legal.privacy.is_some() || !policies.privacy_version.is_empty();
        let age_required = terms_required || privacy_required;
        let mut refused = fvoci_model::Refusals::new();
        if terms_required && !account.accepted_terms() {
            refused.refuse(
                "acceptedTerms",
                fvoci_model::RefusalReason::Required,
                "agreement to the terms of service is required",
            );
        }
        if privacy_required && !account.accepted_privacy() {
            refused.refuse(
                "acceptedPrivacy",
                fvoci_model::RefusalReason::Required,
                "agreement to the privacy policy is required",
            );
        }
        if age_required && !account.confirmed_age() {
            refused.refuse(
                "confirmedAge",
                fvoci_model::RefusalReason::Required,
                "confirmation of age 14 or older is required",
            );
        }
        refused.into_result()?;

        let consented_now = now_millis();
        let record_terms = terms_required || account.accepted_terms();
        let record_privacy = privacy_required || account.accepted_privacy();
        let record_age = age_required || account.confirmed_age();
        Ok(User {
            id: new_id(),
            username: account.username().unwrap_or_default().to_owned(),
            email: account.email().to_owned(),
            name: PersonName {
                custom_name: account.display_name().to_owned(),
                ..PersonName::default()
            },
            password_hash: self.hash(account.password()).await?,
            terms_version: record_terms.then(|| policies.terms_version.clone()),
            terms_accepted_at: record_terms.then_some(consented_now),
            privacy_version: record_privacy.then(|| policies.privacy_version.clone()),
            privacy_accepted_at: record_privacy.then_some(consented_now),
            age_confirmed_at: record_age.then_some(consented_now),
            ..User::default()
        })
    }
}

/// What the store's refusal of a new account is to the client.
pub(crate) fn account_error(error: StoreError) -> AppError {
    match error {
        StoreError::Conflict(Taken::Email) => email_taken(),
        StoreError::Conflict(Taken::Username) => username_taken(),
        // The organization's name is its first workspace's, and a name is one
        // workspace's among those an organization has in use.
        StoreError::Conflict(Taken::WorkspaceName) => {
            AppError::conflict("another workspace of the organization has the name")
                .with_reason(Reason::WorkspaceNameTaken)
                .with_field("organizationName")
        }
        error @ (StoreError::NotFirstUser | StoreError::NoFirstUser) => error.into(),
        error => AppError::from(error).context("unable to store the new account"),
    }
}

fn username_taken() -> AppError {
    AppError::conflict("the username already exists")
        .with_reason(Reason::UsernameTaken)
        .with_field("username")
}

fn email_taken() -> AppError {
    AppError::conflict("the email already exists")
        .with_reason(Reason::EmailTaken)
        .with_field("email")
}
