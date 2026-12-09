//! Organization verified email domains for OIDC SSO login discovery.
//!
//! Administrators of an organization whose plan allows `can_require_sso` may claim
//! corporate email domains and prove ownership via a DNS TXT record on
//! `_fvoci-sso.<domain>`.

use fvoci_model::{
    Capability, DNS_TXT_TOKEN_PREFIX, DomainVerificationMethod, EmailDomain, LoginOptions,
    LoginOrganization, NewOrgVerifiedDomain, OrgVerifiedDomain, email_domain, is_id, new_id,
    signup_valve::SignupValve,
};
use fvoci_store::{DomainClaimResult, DomainVerifyResult};

use super::App;
use crate::auth::secret::new_secret;
use crate::error::{AppError, OrMissing, Reason};

impl App {
    /// Lists every claimed and verified SSO email domain of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn org_verified_domains(&self) -> Result<Vec<OrgVerifiedDomain>, AppError> {
        Ok(self.store().org_verified_domains().await?)
    }

    /// Claims an email domain as pending verification for the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns 400 for an invalid domain, 403 (`plan_limit`, `can_require_sso`) when the
    /// organization's plan does not include enterprise SSO, 404 for a personal space or
    /// revoked administrator standing, 409 (`domain_claimed` or `domain_limit`), and the
    /// store's error.
    pub async fn claim_org_domain(
        &self,
        org_id: &str,
        actor_id: &str,
        new: &NewOrgVerifiedDomain,
    ) -> Result<OrgVerifiedDomain, AppError> {
        if !self.entitlements().await?.can_require_sso {
            return Err(AppError::plan_limit(Capability::CanRequireSso));
        }
        let domain = new.parse_domain()?;
        if self.store().is_own_space().await? {
            return Err(AppError::not_found("organization"));
        }
        if self.store().verified_domain_owner(&domain).await?.is_some() {
            return Err(AppError::conflict(
                "this email domain is already verified by another organization",
            )
            .with_reason(Reason::DomainClaimed)
            .with_field("domain"));
        }
        let token = format!("{DNS_TXT_TOKEN_PREFIX}{}", new_secret());
        match self
            .store()
            .claim_org_domain(&new_id(), &domain, &token, actor_id)
            .await
            .or_missing("organization")?
        {
            DomainClaimResult::Claimed(claimed) => {
                tracing::info!(
                    org_id,
                    domain = %claimed.domain,
                    "an organization claimed an SSO email domain"
                );
                Ok(claimed)
            }
            DomainClaimResult::AlreadyClaimedByOrg => Err(AppError::conflict(
                "this organization already claimed this email domain",
            )
            .with_reason(Reason::DomainClaimed)
            .with_field("domain")),
            DomainClaimResult::TooMany => Err(AppError::conflict(
                "the organization already has as many SSO domains as allowed",
            )
            .with_reason(Reason::DomainLimit)),
        }
    }

    /// Verifies ownership of `domain_id` for the handle's organization using `method`.
    ///
    /// # Errors
    ///
    /// Returns 403 (`plan_limit`, `can_require_sso`) when the organization's plan does
    /// not include enterprise SSO, 404 if the domain claim does not exist, 409
    /// (`domain_verification_failed` or `domain_claimed`), and the store's error.
    pub async fn verify_org_domain(
        &self,
        org_id: &str,
        domain_id: &str,
        actor_id: &str,
        method: DomainVerificationMethod,
    ) -> Result<OrgVerifiedDomain, AppError> {
        if !self.entitlements().await?.can_require_sso {
            return Err(AppError::plan_limit(Capability::CanRequireSso));
        }
        let claim = self
            .store()
            .org_verified_domain(domain_id)
            .await?
            .ok_or_else(|| AppError::not_found("verified domain"))?;
        if claim.verified_at.is_some() {
            return Ok(claim);
        }
        self.prove_domain_ownership(org_id, &claim, method).await?;
        match self
            .store()
            .mark_org_domain_verified(domain_id, actor_id)
            .await
            .or_missing("organization")?
        {
            DomainVerifyResult::Verified(verified) => {
                tracing::info!(
                    org_id,
                    domain = %verified.domain,
                    ?method,
                    "an organization verified an SSO email domain"
                );
                Ok(verified)
            }
            DomainVerifyResult::NotFound => Err(AppError::not_found("verified domain")),
            DomainVerifyResult::ClaimedByAnotherOrg => Err(AppError::conflict(
                "this email domain is already verified by another organization",
            )
            .with_reason(Reason::DomainClaimed)),
        }
    }

    /// Deletes a claimed or verified domain from the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns 404 if the domain claim does not belong to the organization, and the
    /// store's error.
    pub async fn delete_org_verified_domain(
        &self,
        org_id: &str,
        domain_id: &str,
        actor_id: &str,
    ) -> Result<(), AppError> {
        let removed = self
            .store()
            .delete_org_verified_domain(domain_id, actor_id)
            .await
            .or_missing("organization")?;
        if !removed {
            return Err(AppError::not_found("verified domain"));
        }
        tracing::info!(
            org_id,
            domain_id,
            "an organization removed an SSO email domain"
        );
        Ok(())
    }

    /// Releases (deletes) an organization's claimed or verified SSO email domain on
    /// behalf of the platform operator so another organization with DNS control can
    /// claim and verify it. `operator_audit`, if given, is committed atomically in the
    /// same transaction as the deletion.
    ///
    /// # Errors
    ///
    /// Returns 404 if no matching domain claim belongs to `org_id`, and the store's error.
    pub async fn release_org_verified_domain_as_operator(
        &self,
        org_id: &str,
        domain_id: &str,
        operator_audit: Option<&fvoci_store::NewOperatorAudit<'_>>,
    ) -> Result<(), AppError> {
        let Some(domain) = self
            .store()
            .release_org_verified_domain_as_operator(org_id, domain_id, operator_audit)
            .await?
        else {
            return Err(AppError::not_found("verified domain"));
        };
        tracing::info!(
            org_id,
            domain_id,
            %domain,
            "an operator released an organization's SSO email domain"
        );
        Ok(())
    }

    /// What the login page shows: `org_id`, or verified SSO domain discovery via `email`,
    /// or the sole organization of a single-org server, plus registration flags.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn login_options(
        &self,
        org_id: Option<&str>,
        email: Option<&str>,
    ) -> Result<LoginOptions, AppError> {
        let organization = match org_id {
            Some(org_id) if is_id(org_id) => self.store().login_organization(Some(org_id)).await?,
            Some(_) => None,
            None => match email.filter(|value| !value.trim().is_empty()) {
                Some(email) => self.login_organization_by_email(email).await?,
                None if self.settings().takes_several_organizations() => None,
                None => self.store().login_organization(None).await?,
            },
        };
        let has_first_user = self.store().is_bootstrapped().await?;
        let signup_valve = self.store().signup_valve().await?.valve;
        Ok(LoginOptions {
            organization,
            registration_open: !has_first_user
                || (self.settings().takes_several_organizations()
                    && signup_valve != SignupValve::Waitlist),
            organization_required: !has_first_user,
            mail_enabled: self.config().mail_enabled(),
            email_verification: self.verifies_email(),
            signup_valve,
            passkeys: self.relying_party().is_some(),
        })
    }

    /// Resolves an email address (or bare domain) to the organization that holds a
    /// verified claim on that domain and has an enabled OIDC provider.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn login_organization_by_email(
        &self,
        email_or_domain: &str,
    ) -> Result<Option<LoginOrganization>, AppError> {
        let Some(domain) =
            email_domain(email_or_domain).or_else(|| EmailDomain::parse(email_or_domain).ok())
        else {
            return Ok(None);
        };
        Ok(self.store().login_organization_by_domain(&domain).await?)
    }

    async fn prove_domain_ownership(
        &self,
        org_id: &str,
        claim: &OrgVerifiedDomain,
        method: DomainVerificationMethod,
    ) -> Result<(), AppError> {
        match method {
            DomainVerificationMethod::DnsTxt => {
                match self
                    .dns_txt()
                    .has_token(&claim.domain, &claim.verification_token)
                    .await
                {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(AppError::conflict(
                        "matching DNS TXT verification record was not found",
                    )
                    .with_reason(Reason::DomainVerificationFailed)),
                    Err(error) => {
                        tracing::info!(
                            org_id,
                            domain = %claim.domain,
                            %error,
                            "DNS TXT domain verification lookup failed"
                        );
                        Err(AppError::conflict(
                            "DNS TXT lookup could not verify ownership of this domain",
                        )
                        .with_reason(Reason::DomainVerificationFailed))
                    }
                }
            }
        }
    }

    /// Switches DNS TXT verification into deterministic in-memory mock mode for tests.
    #[cfg(feature = "test-util")]
    pub fn enable_mock_dns_txt(&self) {
        self.dns_txt().enable_mock();
    }

    /// Publishes mock DNS TXT records for `name` in tests.
    #[cfg(feature = "test-util")]
    pub fn set_dns_txt_records(&self, name: &str, records: Vec<String>) {
        self.dns_txt().set_mock_records(name, records);
    }
}
