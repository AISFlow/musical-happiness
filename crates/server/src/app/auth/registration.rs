//! Account registration, initial bootstrap checks, and signup error mapping.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{
    CheckedAccount, PersonName, RefusalReason, Refusals, RegisterRequest, Registration, User,
    check_new_password_for, derive_handle_base, new_id,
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
    /// any letter case; 400 for an agreement that is missing or is to a version of a
    /// policy that is not in force ([`App::consent_of`]); and a 429 if the server has too
    /// much password work to do.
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
        let consent = self.consent_of(account).await?;
        let consented_now = now_millis();
        Ok(User {
            id: new_id(),
            username: account.username().unwrap_or_default().to_owned(),
            email: account.email().to_owned(),
            name: PersonName {
                custom_name: account.display_name().to_owned(),
                ..PersonName::default()
            },
            password_hash: self.hash(account.password()).await?,
            terms_accepted_at: consent.terms_version.is_some().then_some(consented_now),
            terms_version: consent.terms_version,
            privacy_accepted_at: consent.privacy_version.is_some().then_some(consented_now),
            privacy_version: consent.privacy_version,
            age_confirmed_at: consent.age_confirmed.then_some(consented_now),
            ..User::default()
        })
    }

    /// What `account` agrees to, by the policies in force now: those it is held to and
    /// recorded with are of one reading, so that nobody is recorded as agreeing to a
    /// version set in between.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `acceptedTerms` and `acceptedPrivacy` (`required`) where the
    /// server asks for the agreement and the account does not give it, or (`invalid`)
    /// where it gives it to another version than the one in force; `confirmedAge`
    /// (`required`) where either is asked for; and the store's error.
    async fn consent_of(&self, account: &CheckedAccount) -> Result<Consent, AppError> {
        let policies = self.store().instance_policies().await?;
        let legal = self.settings().legal();
        let terms = PolicyAgreement {
            member: "acceptedTerms",
            name: "terms of service",
            has_page: legal.terms.is_some(),
            in_force: &policies.terms_version,
            accepted: account.accepted_terms(),
            shown: account.accepted_terms_version(),
        };
        let privacy = PolicyAgreement {
            member: "acceptedPrivacy",
            name: "privacy policy",
            has_page: legal.privacy.is_some(),
            in_force: &policies.privacy_version,
            accepted: account.accepted_privacy(),
            shown: account.accepted_privacy_version(),
        };
        let age_required = terms.is_required() || privacy.is_required();
        let mut refused = Refusals::new();
        terms.check(&mut refused);
        privacy.check(&mut refused);
        if age_required && !account.confirmed_age() {
            refused.refuse(
                "confirmedAge",
                RefusalReason::Required,
                "confirmation of age 14 or older is required",
            );
        }
        refused.into_result()?;
        Ok(Consent {
            terms_version: terms.agreed_version(),
            privacy_version: privacy.agreed_version(),
            age_confirmed: account.confirmed_age(),
        })
    }
}

/// What a new account agreed to, as it is recorded with it.
struct Consent {
    /// The version of the terms of service, empty for terms without one; `None` where
    /// they were neither asked for nor agreed to.
    terms_version: Option<String>,
    /// The version of the privacy policy, as `terms_version` is that of the terms.
    privacy_version: Option<String>,
    age_confirmed: bool,
}

/// A policy of the server, and what a registration says of it.
struct PolicyAgreement<'a> {
    /// The member of the request that agrees to it.
    member: &'static str,
    /// What a refusal calls it.
    name: &'static str,
    /// Whether the server names a page of it.
    has_page: bool,
    /// Its version in force; empty for none.
    in_force: &'a str,
    /// Whether the registrant agreed to it.
    accepted: bool,
    /// The version the registrant was shown; `None` where the request does not say.
    shown: Option<&'a str>,
}

impl PolicyAgreement<'_> {
    /// Whether an account agrees to it: the server names its page, or a version of it.
    fn is_required(&self) -> bool {
        self.has_page || !self.in_force.is_empty()
    }

    /// Refuses a registration that does not agree to it where it must, and one that
    /// agrees to another version than the one in force. A policy without a version in
    /// force is agreed to whatever was shown: there is none to compare.
    fn check(&self, refused: &mut Refusals) {
        if self.is_required() && !self.accepted {
            refused.refuse(
                self.member,
                RefusalReason::Required,
                format!("agreement to the {} is required", self.name),
            );
        } else if !self.in_force.is_empty()
            && self.shown.is_some_and(|shown| shown != self.in_force)
        {
            refused.refuse(
                self.member,
                RefusalReason::Invalid,
                format!(
                    "the {} changed since the version that was agreed to",
                    self.name
                ),
            );
        }
    }

    /// The version to record as agreed to; `None` without an agreement.
    fn agreed_version(&self) -> Option<String> {
        self.accepted.then(|| self.in_force.to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What is refused of an agreement: `None` where it stands.
    fn reason(agreement: &PolicyAgreement<'_>) -> Option<RefusalReason> {
        let mut refused = Refusals::new();
        agreement.check(&mut refused);
        assert!(refused.len() <= 1, "one policy is refused once");
        refused.iter().next().map(|refusal| refusal.reason)
    }

    #[test]
    fn an_agreement_is_to_the_version_in_force_or_to_none() {
        let (required, stale) = (Some(RefusalReason::Required), Some(RefusalReason::Invalid));
        // The page, the version in force, the agreement, the version shown.
        for (has_page, in_force, accepted, shown, expected) in [
            // Nothing is asked for: nothing is refused.
            (false, "", false, None, None),
            (false, "", true, Some("v1"), None),
            // Asked for, by the page or by the version, and not given.
            (true, "", false, None, required),
            (false, "v2", false, None, required),
            (true, "v2", false, Some("v1"), required),
            // Given by a client that does not say to what.
            (true, "v2", true, None, None),
            // Given to what is in force, and to what is no more.
            (true, "v2", true, Some("v2"), None),
            (false, "v2", true, Some("v1"), stale),
            (true, "v2", true, Some(""), stale),
            // A page without a version has none to compare.
            (true, "", true, Some(""), None),
            (true, "", true, Some("v1"), None),
        ] {
            let agreement = PolicyAgreement {
                member: "acceptedTerms",
                name: "terms of service",
                has_page,
                in_force,
                accepted,
                shown,
            };
            let case = (has_page, in_force, accepted, shown);
            assert_eq!(reason(&agreement), expected, "{case:?}");
            let recorded = accepted.then(|| in_force.to_owned());
            assert_eq!(agreement.agreed_version(), recorded, "{case:?}");
        }
    }
}
