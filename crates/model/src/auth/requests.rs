//! The bodies of the requests that sign in, register and change a password.

use std::fmt;

use super::{CheckedAccount, NewAccount, check_new_password, organization_name};
use crate::refusal::{RefusalReason, Refusals};
use serde::{Deserialize, Serialize};

/// What a sign-in sends: the email address of the account, in any letter case, and its
/// password.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct LoginRequest {
    /// The email address of the account to sign in to; white space around it and its
    /// letter case make no difference.
    pub email: String,
    /// The password of the account that `email` names.
    pub password: String,
}

impl fmt::Debug for LoginRequest {
    /// Leaves out the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("email", &self.email)
            .finish_non_exhaustive()
    }
}

/// A request to register a new user.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct RegisterRequest {
    /// The handle the account is @mentioned by, read as `patchMe` reads it; left out or
    /// blank, the server makes one of the email address: the part before the `@`
    /// without a `+tag`, in lower case, numbered (`young-2`) where somebody has it.
    #[schema(max_length = 64)]
    pub username: String,
    /// The email address (at most 254 UTF-8 bytes).
    pub email: String,
    /// The password the account is to have: at least 8 characters and at most 1024
    /// UTF-8 bytes without control characters, combining at least 3 character types with
    /// 8+ characters or 2+ types with 10+ characters, with fewer than 4 identical
    /// consecutive characters and distinct from the account's handle and email.
    #[schema(min_length = 8)]
    pub password: String,
    /// The name to be shown by; may be left out or empty for none, not `null`. Checked
    /// as `patchMe` checks it: at most 64 UTF-16 code units without control characters.
    #[serde(rename = "displayName")]
    #[schema(max_length = 64)]
    pub display_name: String,
    /// The name of the organization the account starts, and of that organization's
    /// first workspace (at most 64 UTF-16 code units). Left out or blank for none: the
    /// account starts with its own space alone, and may start an organization later
    /// (`createOrganization`).
    // Validated by `organization_name`.
    #[serde(rename = "organizationName")]
    #[schema(max_length = 64)]
    pub organization_name: String,
    /// The language tag of the screen the request comes from (`ko`, `en-GB`): the
    /// language of the mail that confirms the address, where the server asks for that
    /// (English, Korean); unknown or longer tags are safely ignored and fall back to
    /// English.
    pub language: String,
    /// Whether the registrant agreed to the terms of service (required when `termsUrl`
    /// or `termsVersion` is configured).
    #[serde(rename = "acceptedTerms")]
    pub accepted_terms: bool,
    /// Whether the registrant agreed to the privacy policy (required when `privacyUrl`
    /// or `privacyVersion` is configured).
    #[serde(rename = "acceptedPrivacy")]
    pub accepted_privacy: bool,
    /// Whether the registrant confirmed being at least 14 years old (required when policy
    /// consent is configured).
    #[serde(rename = "confirmedAge")]
    pub confirmed_age: bool,
    /// The version of the terms of service the registrant was shown (`termsVersion` of
    /// `getClientConfig`), empty for terms shown without one: where another is in force
    /// by now, `acceptedTerms` is refused as `invalid`. Left out, the agreement is to the
    /// version in force.
    #[serde(
        rename = "acceptedTermsVersion",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(max_length = 64)]
    pub accepted_terms_version: Option<String>,
    /// The version of the privacy policy the registrant was shown (`privacyVersion` of
    /// `getClientConfig`), read as `acceptedTermsVersion` is, for `acceptedPrivacy`.
    #[serde(
        rename = "acceptedPrivacyVersion",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(max_length = 64)]
    pub accepted_privacy_version: Option<String>,
}

impl RegisterRequest {
    /// Checks the request's parameters, all of them.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused, in the order of the members: the handle if one is
    /// given and [`handle`](super::handle) refuses it, the email address if it is blank or not well
    /// formed, the display name if it is not one ([`display_name`](super::display_name)), the
    /// password if [`check_new_password_for`](super::check_new_password_for) refuses it (empty,
    /// control characters, shorter than
    /// [`MINIMUM_PASSWORD_LENGTH`](super::MINIMUM_PASSWORD_LENGTH), longer than
    /// [`MAXIMUM_PASSWORD_BYTES`](super::MAXIMUM_PASSWORD_BYTES), insufficient character-class
    /// diversity, 4+ identical consecutive characters, or matching the handle, the one the address
    /// makes where none is given, or the email), and the organization name if there is one and it
    /// is not one ([`organization_name`]).
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = self.account().refusals();
        if let Some(Err(error)) = self.organization().map(organization_name) {
            refused.push(error.into());
        }
        refused.into_result()
    }

    /// The name of the organization the account starts, as the request has it; `None`
    /// for a request that names none (left out, or blank), whose account starts with
    /// its own space alone.
    #[must_use]
    pub fn organization(&self) -> Option<&str> {
        Some(self.organization_name.as_str()).filter(|name| !name.trim().is_empty())
    }

    /// As [`RegisterRequest::validate`], where the request must name an organization:
    /// until a server has its first user, who starts the server's own organization. A
    /// request that names none is refused for that with whatever else is wrong in it.
    ///
    /// # Errors
    ///
    /// As [`RegisterRequest::validate`], and for a name that is left out or blank.
    pub fn validate_as_first(&self) -> Result<(), Refusals> {
        let mut refused = self.account().refusals();
        if let Err(error) = organization_name(&self.organization_name) {
            refused.push(error.into());
        }
        refused.into_result()
    }

    /// The refusal of a request that names no organization where one must be named
    /// ([`RegisterRequest::validate_as_first`]), by itself.
    #[must_use]
    pub fn organization_required() -> Refusals {
        let mut refused = Refusals::new();
        if let Err(error) = organization_name("") {
            refused.push(error.into());
        }
        refused
    }

    /// The request with its account tidied ([`NewAccount::tidied`]) and its organization name
    /// as it is stored if it is one, and empty if it is blank: what is refused stays
    /// as it was sent, to be refused by [`RegisterRequest::validate`].
    #[must_use]
    pub fn tidied(self) -> Self {
        let account = self.account().tidied();
        let organization_name = match self.organization() {
            Some(name) => organization_name(name).unwrap_or(self.organization_name),
            None => String::new(),
        };
        Self {
            username: account.username,
            email: account.email,
            password: account.password,
            display_name: account.display_name,
            organization_name,
            language: self.language,
            accepted_terms: account.accepted_terms,
            accepted_privacy: account.accepted_privacy,
            confirmed_age: account.confirmed_age,
            accepted_terms_version: account.accepted_terms_version,
            accepted_privacy_version: account.accepted_privacy_version,
        }
    }

    /// The account the request asks for, without the organization it starts.
    #[must_use]
    pub fn account(&self) -> NewAccount {
        NewAccount {
            username: self.username.clone(),
            email: self.email.clone(),
            password: self.password.clone(),
            display_name: self.display_name.clone(),
            accepted_terms: self.accepted_terms,
            accepted_privacy: self.accepted_privacy,
            confirmed_age: self.confirmed_age,
            accepted_terms_version: self.accepted_terms_version.clone(),
            accepted_privacy_version: self.accepted_privacy_version.clone(),
        }
    }

    /// The registration the request asks for, tidied ([`RegisterRequest::tidied`]), if
    /// it is one then ([`RegisterRequest::validate`]).
    ///
    /// # Errors
    ///
    /// As [`RegisterRequest::validate`], of the tidied request.
    pub fn check(self) -> Result<Registration, Refusals> {
        let tidied = self.tidied();
        tidied.validate()?;
        Ok(tidied.into_registration())
    }

    /// As [`RegisterRequest::check`], where the request must name an organization
    /// ([`RegisterRequest::validate_as_first`]).
    ///
    /// # Errors
    ///
    /// As [`RegisterRequest::validate_as_first`], of the tidied request.
    pub fn check_as_first(self) -> Result<Registration, Refusals> {
        let tidied = self.tidied();
        tidied.validate_as_first()?;
        Ok(tidied.into_registration())
    }

    /// The registration of a request that was tidied and found good.
    fn into_registration(self) -> Registration {
        let organization_name = Some(self.organization_name).filter(|name| !name.trim().is_empty());
        Registration {
            account: CheckedAccount(NewAccount {
                username: self.username,
                email: self.email,
                password: self.password,
                display_name: self.display_name,
                accepted_terms: self.accepted_terms,
                accepted_privacy: self.accepted_privacy,
                confirmed_age: self.confirmed_age,
                accepted_terms_version: self.accepted_terms_version,
                accepted_privacy_version: self.accepted_privacy_version,
            }),
            organization_name,
            language: self.language,
        }
    }
}

/// A registration that was tidied and found good ([`RegisterRequest::check`]): the
/// account to make, the organization it starts if it names one, and the language of
/// the screen it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    account: CheckedAccount,
    organization_name: Option<String>,
    language: String,
}

impl Registration {
    /// The account to make.
    #[must_use]
    pub fn account(&self) -> &CheckedAccount {
        &self.account
    }

    /// The name of the organization the account starts, as it is stored; `None` for
    /// a registration that names none, whose account starts with its own space alone.
    #[must_use]
    pub fn organization(&self) -> Option<&str> {
        self.organization_name.as_deref()
    }

    /// The language tag of the screen the registration came from, as it was sent.
    #[must_use]
    pub fn language(&self) -> &str {
        &self.language
    }
}

impl fmt::Debug for RegisterRequest {
    /// Leaves out the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("username", &self.username)
            .field("email", &self.email)
            .field("display_name", &self.display_name)
            .field("organization_name", &self.organization_name)
            .finish_non_exhaustive()
    }
}

/// A request to change a user's password.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    /// The current password.
    pub old_password: String,
    /// The password to change to: checked against the Korean PIPA password creation
    /// rules (8+ characters with 3+ character types or 10+ characters with 2+ types, at
    /// most 1024 UTF-8 bytes, no control characters, fewer than 4 identical consecutive
    /// characters, and distinct from the account's handle and email).
    #[schema(min_length = 8)]
    pub new_password: String,
}

impl ChangePasswordRequest {
    /// Checks the request's parameters, both of them.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: the old password if it is empty, and the new one if
    /// [`check_new_password`] refuses it (empty, control characters, shorter than
    /// [`MINIMUM_PASSWORD_LENGTH`](super::MINIMUM_PASSWORD_LENGTH), longer than
    /// [`MAXIMUM_PASSWORD_BYTES`](super::MAXIMUM_PASSWORD_BYTES), insufficient character-class
    /// diversity, or 4+ identical consecutive characters).
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if self.old_password.is_empty() {
            refused.refuse(
                "oldPassword",
                RefusalReason::Required,
                "old password is required",
            );
        }
        if self.new_password.is_empty() {
            refused.refuse(
                "newPassword",
                RefusalReason::Required,
                "new password is required",
            );
        } else if let Err(error) = check_new_password(&self.new_password) {
            refused.push(error.about("newPassword").into());
        }
        refused.into_result()
    }
}

impl fmt::Debug for ChangePasswordRequest {
    /// Leaves out both passwords.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangePasswordRequest")
            .finish_non_exhaustive()
    }
}

/// A request to give an account that has no password its first one.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct SetPasswordRequest {
    /// The password to sign in with from now on: checked against the Korean PIPA password
    /// creation rules (8+ characters with 3+ character types or 10+ characters with 2+
    /// types, at most 1024 UTF-8 bytes, no control characters, fewer than 4 identical
    /// consecutive characters, and distinct from the account's handle and email).
    #[schema(min_length = 8)]
    pub password: String,
}

impl SetPasswordRequest {
    /// Checks the password.
    ///
    /// # Errors
    ///
    /// Returns `password` refused if [`check_new_password`] refuses it (empty, control characters,
    /// shorter than [`MINIMUM_PASSWORD_LENGTH`](super::MINIMUM_PASSWORD_LENGTH), longer than
    /// [`MAXIMUM_PASSWORD_BYTES`](super::MAXIMUM_PASSWORD_BYTES), insufficient character-class
    /// diversity, or 4+ identical consecutive characters).
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Err(error) = check_new_password(&self.password) {
            refused.push(error.into());
        }
        refused.into_result()
    }
}

impl fmt::Debug for SetPasswordRequest {
    /// Leaves out the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetPasswordRequest").finish_non_exhaustive()
    }
}

/// A request of a session to be taken as one that has shown its account's password.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ConfirmPasswordRequest {
    /// The account's password.
    pub password: String,
}

impl fmt::Debug for ConfirmPasswordRequest {
    /// Leaves out the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfirmPasswordRequest")
            .finish_non_exhaustive()
    }
}
