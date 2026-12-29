//! Login, registration and password-change requests.

mod password;
mod requests;

pub use requests::{
    ChangePasswordRequest, ConfirmPasswordRequest, LoginRequest, RegisterRequest, Registration,
    SetPasswordRequest,
};

#[cfg(test)]
mod tests;

use std::fmt;

use crate::allowlist::utf16_len;
use crate::compliance::policy_version;
use crate::handle::{chooses_handle, derive_handle_base, handle, made_handle_in_password};
use crate::hidden::is_hidden_in_name;
use crate::name::{self, Named};
use crate::problem::json_pointer;
use crate::refusal::{Refusal, RefusalReason, Refusals};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use self::password::{
    EMAIL_LOCAL_PART_MIN_CHARS, MAX_CONSECUTIVE_IDENTICAL_CHARS, MAXIMUM_PASSWORD_BYTES,
    MINIMUM_PASSWORD_LENGTH, TWO_CLASS_MINIMUM_PASSWORD_LENGTH, check_new_password,
    check_new_password_for,
};

/// The longest email address, in bytes (RFC 5321).
pub const MAXIMUM_EMAIL_BYTES: usize = 254;

/// The longest display name, in UTF-16 code units as the web app counts text.
pub const DISPLAY_NAME_MAX_LENGTH: usize = 64;

/// Reads a display name a user chooses: without the white space around it, empty for
/// none; else at most [`DISPLAY_NAME_MAX_LENGTH`] UTF-16 code units without control
/// characters (PostgreSQL stores no U+0000) and without characters that show nothing,
/// break a line or turn the text around. Returns the name to store.
///
/// # Errors
///
/// Returns an [`AuthParamError`] for `displayName` if the name is too long or holds a
/// character it may not.
pub fn display_name(raw: &str) -> Result<String, AuthParamError> {
    let name = raw.trim();
    if utf16_len(name) > DISPLAY_NAME_MAX_LENGTH {
        return Err(AuthParamError::new(
            "displayName",
            RefusalReason::TooLong,
            format!("a display name has at most {DISPLAY_NAME_MAX_LENGTH} characters"),
        ));
    }
    if name.chars().any(is_hidden_in_name) {
        return Err(AuthParamError::new(
            "displayName",
            RefusalReason::InvalidCharacters,
            "a display name has no control characters, and none that show nothing or turn \
             the text around",
        ));
    }
    Ok(name.to_owned())
}

/// The longest name of an organization, in UTF-16 code units as the web app counts text.
pub const ORGANIZATION_NAME_MAX_LENGTH: usize = 64;

/// Reads the name of the organization somebody starts by signing up, which is the
/// name of its first workspace too, by the rule of [`crate::required_name`].
///
/// # Errors
///
/// Returns an [`AuthParamError`] for `organizationName` if the name is blank, too long or
/// holds a character it may not.
pub fn organization_name(raw: &str) -> Result<String, AuthParamError> {
    name::required_name(raw, Named::Organization)
}

// An organization is named as a person is: one rule for both.
const _: () = assert!(
    ORGANIZATION_NAME_MAX_LENGTH == DISPLAY_NAME_MAX_LENGTH,
    "an organization's name is read by the rule of a display name"
);

/// A request parameter of an authentication request is missing or malformed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct AuthParamError {
    field: &'static str,
    reason: RefusalReason,
    message: String,
}

impl AuthParamError {
    /// Creates an error about the request member `field`, with the cause a client
    /// chooses its words by and a message that is sent to the client as is.
    pub fn new(field: &'static str, reason: RefusalReason, message: impl Into<String>) -> Self {
        Self {
            field,
            reason,
            message: message.into(),
        }
    }

    /// Why the member was refused.
    pub fn reason(&self) -> RefusalReason {
        self.reason
    }

    /// The name of the request member the error is about, as it is spelled on the wire.
    pub fn field(&self) -> &'static str {
        self.field
    }

    /// The same error about another request member: for a rule that several requests
    /// apply to members of different names.
    #[must_use]
    pub fn about(mut self, field: &'static str) -> Self {
        self.field = field;
        self
    }
}

impl From<AuthParamError> for Refusal {
    fn from(error: AuthParamError) -> Self {
        Self {
            pointer: json_pointer(error.field),
            reason: error.reason,
            detail: error.message,
        }
    }
}

/// The account somebody asks for: who registers, and who accepts an invitation
/// without having one.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct NewAccount {
    /// The handle the account is @mentioned by; left out or blank for one made of the
    /// email address ([`crate::derive_handle_base`]), as `register` makes it.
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

impl fmt::Debug for NewAccount {
    /// Leaves out the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewAccount")
            .field("username", &self.username)
            .field("email", &self.email)
            .field("display_name", &self.display_name)
            .finish_non_exhaustive()
    }
}

/// Maximum length in Unicode scalar values of [`NewAccount::username`].
pub const USERNAME_MAX_LENGTH: usize = 64;

/// An account asked for that was tidied and found good ([`NewAccount::check`]): what an
/// account is made of.
#[derive(Clone, PartialEq, Eq)]
pub struct CheckedAccount(NewAccount);

impl CheckedAccount {
    /// The handle the account chose, without the white space around it; `None` for an
    /// account that chose none, whose handle the store makes of its address as it is
    /// stored ([`crate::derive_handle_base`]).
    #[must_use]
    pub fn username(&self) -> Option<&str> {
        Some(self.0.username.as_str()).filter(|name| !name.is_empty())
    }

    /// The email address, without the white space around it.
    #[must_use]
    pub fn email(&self) -> &str {
        &self.0.email
    }

    /// The made handle the account must not be given, though nobody may have it: for
    /// an account that chose none, its password where that is one of the numbered or
    /// random handles its address makes ([`made_handle_in_password`]), which a handle
    /// would show to everybody. `None` for any other account. Passed over as the handle
    /// is chosen, not refused: a refusal would tell whether the handles before it are
    /// taken.
    #[must_use]
    pub fn skipped_handle(&self) -> Option<String> {
        if self.username().is_some() {
            return None;
        }
        made_handle_in_password(self.email(), self.password())
    }

    /// The password, as it was sent.
    #[must_use]
    pub fn password(&self) -> &str {
        &self.0.password
    }

    /// The name to be shown by, as it is stored; empty for none.
    #[must_use]
    pub fn display_name(&self) -> &str {
        &self.0.display_name
    }

    /// Whether the registrant agreed to the terms of service.
    #[must_use]
    pub const fn accepted_terms(&self) -> bool {
        self.0.accepted_terms
    }

    /// Whether the registrant agreed to the privacy policy.
    #[must_use]
    pub const fn accepted_privacy(&self) -> bool {
        self.0.accepted_privacy
    }

    /// Whether the registrant confirmed being at least 14 years old.
    #[must_use]
    pub const fn confirmed_age(&self) -> bool {
        self.0.confirmed_age
    }

    /// The version of the terms of service the registrant was shown, empty for terms
    /// without one; `None` where the request does not say.
    #[must_use]
    pub fn accepted_terms_version(&self) -> Option<&str> {
        self.0.accepted_terms_version.as_deref()
    }

    /// The version of the privacy policy the registrant was shown, as
    /// [`CheckedAccount::accepted_terms_version`] says that of the terms.
    #[must_use]
    pub fn accepted_privacy_version(&self) -> Option<&str> {
        self.0.accepted_privacy_version.as_deref()
    }
}

impl fmt::Debug for CheckedAccount {
    /// Leaves out the password, as [`NewAccount`]'s does.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CheckedAccount").field(&self.0).finish()
    }
}

impl NewAccount {
    /// The account tidied ([`NewAccount::tidied`]), if it is one to make then
    /// ([`NewAccount::validate`]).
    ///
    /// # Errors
    ///
    /// As [`NewAccount::validate`], of the tidied account.
    pub fn check(self) -> Result<CheckedAccount, Refusals> {
        let tidied = self.tidied();
        tidied.validate()?;
        Ok(CheckedAccount(tidied))
    }

    /// The account with its name, its address and the versions of the policies it was
    /// shown without the white space around them, and its display name as it is stored if
    /// it is one: what is refused stays as it was sent, to be refused by
    /// [`NewAccount::validate`].
    #[must_use]
    pub fn tidied(mut self) -> Self {
        self.email = self.email.trim().to_owned();
        if !self.username.chars().any(is_hidden_in_name) {
            self.username = self.username.trim().to_owned();
        }
        if let Ok(name) = display_name(&self.display_name) {
            self.display_name = name;
        }
        for (member, shown) in [
            ("acceptedTermsVersion", &mut self.accepted_terms_version),
            ("acceptedPrivacyVersion", &mut self.accepted_privacy_version),
        ] {
            if let Some(version) = shown
                && let Ok(read) = policy_version(member, version)
            {
                *version = read;
            }
        }
        self
    }

    /// Checks the account's members, all of them.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused, in the order of the members: the handle if
    /// one is given and [`handle`] refuses it (longer than [`USERNAME_MAX_LENGTH`], or
    /// holding `@`, control, or invisible/direction-override characters), the email
    /// address if it is blank or not well formed, the display name if it is not one
    /// ([`display_name`]), the password if [`check_new_password_for`] refuses it
    /// (empty, control characters, shorter than [`MINIMUM_PASSWORD_LENGTH`], longer than
    /// [`MAXIMUM_PASSWORD_BYTES`], insufficient character-class diversity, 4+ identical
    /// consecutive characters, or matching the handle, the one the address makes where
    /// none is given, or the email), and the version of a policy that is none
    /// ([`policy_version`]).
    pub fn validate(&self) -> Result<(), Refusals> {
        self.refusals().into_result()
    }

    /// What of the account is refused.
    fn refusals(&self) -> Refusals {
        let mut refused = Refusals::new();
        // Blank, the handle is made of the address as the account is stored. White space
        // a handle may not hold is no blank: it is a handle chosen, and refused.
        let chosen = chooses_handle(&self.username);
        if chosen && let Err(error) = handle(&self.username) {
            refused.push(error.into());
        }
        if self.email.trim().is_empty() {
            refused.refuse("email", RefusalReason::Required, "email is required");
        } else if self.email.len() > MAXIMUM_EMAIL_BYTES {
            refused.refuse(
                "email",
                RefusalReason::TooLong,
                format!("email must be at most {MAXIMUM_EMAIL_BYTES} bytes"),
            );
        } else if !is_email_valid(&self.email) {
            refused.refuse(
                "email",
                RefusalReason::InvalidFormat,
                "invalid email format",
            );
        }
        if let Err(error) = display_name(&self.display_name) {
            refused.push(error.into());
        }
        // A made handle is known once it is stored: what it is made of is asked here.
        let handle = if chosen {
            self.username.clone()
        } else {
            derive_handle_base(&self.email)
        };
        if let Err(error) =
            check_new_password_for(&self.password, Some(&handle), Some(self.email.as_str()))
        {
            refused.push(error.into());
        }
        for (member, shown) in [
            ("acceptedTermsVersion", &self.accepted_terms_version),
            ("acceptedPrivacyVersion", &self.accepted_privacy_version),
        ] {
            if let Some(version) = shown
                && let Err(error) = policy_version(member, version)
            {
                refused.push(error.into());
            }
        }
        refused
    }
}

/// A request of an account to start an organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewOrganization {
    /// The name of the organization, and of its first workspace: read as
    /// `organizationName` of `register` is (1 to 64 UTF-16 code units).
    #[schema(min_length = 1, max_length = 64)]
    pub name: String,
}

impl NewOrganization {
    /// The name as it is stored: read by the rule of [`organization_name`].
    ///
    /// # Errors
    ///
    /// Returns an [`AuthParamError`] that names `name` if the name is blank, too long
    /// or has a character a name may not have.
    pub fn stored_name(&self) -> Result<String, AuthParamError> {
        organization_name(&self.name).map_err(|error| error.about("name"))
    }
}

/// Returns `true` if `email` has the shape of an email address.
///
/// The address must be 3 to 254 bytes long: a local part of ASCII letters, digits and
/// ``.!#$%&'*+/=?^_`{|}~-``, an `@`, and a domain of dot-separated labels. Each label is
/// 1 to 63 ASCII letters, digits and hyphens, and neither starts nor ends with a hyphen.
pub fn is_email_valid(email: &str) -> bool {
    if !(3..=MAXIMUM_EMAIL_BYTES).contains(&email.len()) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    let local_ok = !local.is_empty()
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b));
    local_ok && domain.split('.').all(is_domain_label)
}

fn is_domain_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let (Some(first), Some(last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    bytes.len() <= 63
        && first.is_ascii_alphanumeric()
        && last.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}
