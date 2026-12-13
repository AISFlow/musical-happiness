//! Passkeys on the wire: an account's WebAuthn credentials (a platform authenticator such
//! as Touch ID, Face ID or Windows Hello, or a security key such as a `YubiKey`), the
//! options that start a ceremony in the browser, what the browser answers, and the
//! step-up a session made last.
//!
//! The options and the answers are the JSON forms WebAuthn Level 3 gives them
//! (`PublicKeyCredentialCreationOptionsJSON`, `RegistrationResponseJSON` and the like):
//! binary members are base64url without padding.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The most passkeys an account keeps.
pub const PASSKEYS_PER_ACCOUNT_MAX: usize = 20;

/// The most characters of a passkey's label.
pub const PASSKEY_LABEL_MAX_CHARS: usize = 64;

/// How long the browser is given to answer a ceremony, in milliseconds: the challenge
/// lives as long.
pub const PASSKEY_CEREMONY_MILLIS: i64 = 5 * 60 * 1000;

/// What a session showed of its account to step up: its password, or a passkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepUpMethod {
    /// The account's password (`confirmPassword`).
    Password,
    /// A passkey of the account (`finishPasskeyStepUp`).
    Passkey,
}

impl StepUpMethod {
    /// The wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Passkey => "passkey",
        }
    }
}

impl FromStr for StepUpMethod {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "password" => Ok(Self::Password),
            "passkey" => Ok(Self::Passkey),
            other => Err(format!("{other:?} is no step-up method")),
        }
    }
}

/// The step-up a session made last: when, and with what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepUp {
    /// When, in milliseconds since the Unix epoch.
    pub at: i64,
    /// What the session showed.
    pub method: StepUpMethod,
}

impl StepUp {
    /// Whether it was made no more than `window` milliseconds before `now`.
    #[must_use]
    pub fn within(self, now: i64, window: i64) -> bool {
        self.at <= now && now.saturating_sub(self.at) <= window
    }
}

/// How long a step-up stands, in milliseconds: 15 minutes.
pub const STEP_UP_WINDOW_MILLIS: i64 = 15 * 60 * 1000;

/// How long a passkey registered via a password step-up waits before it satisfies an
/// organization's `require_passkey` policy that was already enabled: 24 hours.
pub const PASSKEY_PASSWORD_COOLDOWN_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// How an account proved itself when it registered a passkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasskeyMadeBy {
    /// Registered after a password step-up (or chained from one still in cooldown).
    Password,
    /// Registered after a passkey step-up (`PasskeyOnly`).
    Passkey,
    /// Registered on a passwordless account after a fresh provider sign-in.
    Bootstrap,
}

impl PasskeyMadeBy {
    /// The database spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Passkey => "passkey",
            Self::Bootstrap => "bootstrap",
        }
    }
}

impl FromStr for PasskeyMadeBy {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "password" => Ok(Self::Password),
            "passkey" => Ok(Self::Passkey),
            "bootstrap" => Ok(Self::Bootstrap),
            other => Err(format!("{other:?} is no passkey enrollment method")),
        }
    }
}

/// What the session can step up with, and its last step-up (`getStepUp`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StepUpState {
    /// When the session last stepped up, if it did within the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stepped_up_at: Option<i64>,
    /// With what.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<StepUpMethod>,
    /// How long a step-up stands, in milliseconds.
    pub window_millis: i64,
    /// Whether the account has a password to step up with.
    pub password: bool,
    /// Whether it has a passkey to step up with, on a server that takes passkeys.
    pub passkey: bool,
}

/// A passkey of the account, as its person sees it in their settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Passkey {
    /// The passkey's identifier (not the credential's).
    pub id: String,
    /// The name its person gave it: `MacBook Touch ID`, `YubiKey 5C`.
    pub label: String,
    /// When it was registered, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it last signed in or stepped up, in milliseconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
    /// Whether the authenticator may copy it to the person's other devices (a synced
    /// passkey); `false` for one bound to its device, as a security key's is.
    pub backup_eligible: bool,
    /// Whether it was copied so when it was last used.
    pub backed_up: bool,
    /// How the browser said it reaches the authenticator (`internal`, `usb`, `nfc`,
    /// `ble`, `hybrid`), as hints for the next ceremony.
    pub transports: Vec<String>,
}

/// The relying party of a ceremony: the server, by the host of its `server_url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRelyingParty {
    /// The host of the server's `server_url`.
    pub id: String,
    /// What the browser shows of the server.
    pub name: String,
}

/// The account a passkey is made for, as the authenticator keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyUser {
    /// The account's user handle: its identifier's 16 bytes, base64url.
    pub id: String,
    /// The account's email address, or its handle where it has none.
    pub name: String,
    /// The account's name as people see it.
    pub display_name: String,
}

/// An algorithm the server takes, as COSE numbers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAlgorithm {
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// `-7` (ES256), `-8` (`EdDSA`) or `-257` (RS256).
    pub alg: i32,
}

/// A credential the ceremony names: one the account has, not to be made again, or one
/// that may answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyDescriptor {
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The credential's identifier, base64url.
    pub id: String,
    /// The transports the browser said the authenticator has.
    pub transports: Vec<String>,
}

/// What the authenticator is asked to be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAuthenticatorSelection {
    /// Always `required`: a passkey is found by the authenticator, without a name typed.
    pub resident_key: String,
    /// Always `true`, for browsers that read no `residentKey`.
    pub require_resident_key: bool,
    /// Always `required`: the authenticator checks its person (a fingerprint, a face, a
    /// PIN), not only that somebody is there.
    pub user_verification: String,
}

/// The options of `navigator.credentials.create()` that make a passkey
/// (`PublicKeyCredentialCreationOptionsJSON`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreationOptions {
    /// The one-time challenge, base64url.
    pub challenge: String,
    /// The server.
    pub rp: PasskeyRelyingParty,
    /// The account.
    pub user: PasskeyUser,
    /// The algorithms the server takes, the one it prefers first.
    pub pub_key_cred_params: Vec<PasskeyAlgorithm>,
    /// How long the browser waits for its person, in milliseconds.
    pub timeout: u32,
    /// The account's passkeys, which the authenticator does not make again.
    pub exclude_credentials: Vec<PasskeyDescriptor>,
    /// What the authenticator is asked to be.
    pub authenticator_selection: PasskeyAuthenticatorSelection,
    /// Always `none`: the server does not ask who made the authenticator.
    pub attestation: String,
}

/// The options of `navigator.credentials.get()` that ask for a passkey
/// (`PublicKeyCredentialRequestOptionsJSON`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRequestOptions {
    /// The one-time challenge, base64url.
    pub challenge: String,
    /// The host of the server's `server_url`.
    pub rp_id: String,
    /// How long the browser waits for its person, in milliseconds.
    pub timeout: u32,
    /// The passkeys that may answer: the account's for a step-up; none to sign in,
    /// where the authenticator offers what it has for the server.
    pub allow_credentials: Vec<PasskeyDescriptor>,
    /// Always `required`.
    pub user_verification: String,
}

/// The authenticator's answer to `create()` (`AuthenticatorAttestationResponseJSON`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct PasskeyAttestationResponse {
    /// The client data the browser signed for, base64url.
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    /// The attestation object (CBOR), base64url.
    #[serde(rename = "attestationObject")]
    pub attestation_object: String,
    /// `getTransports()`.
    pub transports: Vec<String>,
}

/// A passkey the browser made (`RegistrationResponseJSON`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PasskeyRegistration {
    /// The credential's identifier, base64url.
    pub id: String,
    /// The same, base64url.
    pub raw_id: String,
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The authenticator's answer.
    pub response: PasskeyAttestationResponse,
}

/// A request to keep a passkey the browser made.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewPasskey {
    /// The name to give it: 1 to 64 characters, no control character.
    #[schema(min_length = 1, max_length = 64)]
    pub label: String,
    /// What the browser made.
    pub credential: PasskeyRegistration,
}

/// The authenticator's answer to `get()` (`AuthenticatorAssertionResponseJSON`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct PasskeyAssertionResponse {
    /// The client data the browser signed for, base64url.
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    /// The authenticator data, base64url.
    #[serde(rename = "authenticatorData")]
    pub authenticator_data: String,
    /// The signature over the authenticator data and the client data's digest,
    /// base64url.
    pub signature: String,
    /// The user handle the passkey was made with, base64url; required to sign in.
    #[serde(rename = "userHandle", skip_serializing_if = "Option::is_none")]
    pub user_handle: Option<String>,
}

/// A passkey's answer to a challenge (`AuthenticationResponseJSON`): to sign in, or to
/// step up.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PasskeyAssertion {
    /// The credential's identifier, base64url.
    pub id: String,
    /// The same, base64url.
    pub raw_id: String,
    /// Always `public-key`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The authenticator's answer.
    pub response: PasskeyAssertionResponse,
}

/// A request to rename a passkey.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PasskeyRename {
    /// The new name: 1 to 64 characters, no control character.
    #[schema(min_length = 1, max_length = 64)]
    pub label: String,
}

/// A passkey's label, trimmed, if it is one: 1 to [`PASSKEY_LABEL_MAX_CHARS`]
/// characters, no control character.
#[must_use]
pub fn passkey_label(label: &str) -> Option<String> {
    let label = label.trim();
    let chars = label.chars().count();
    (chars > 0 && chars <= PASSKEY_LABEL_MAX_CHARS && !label.chars().any(char::is_control))
        .then(|| label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_trimmed_and_held_to_its_length() {
        assert_eq!(
            passkey_label("  YubiKey 5C "),
            Some("YubiKey 5C".to_owned())
        );
        assert_eq!(passkey_label("   "), None);
        assert_eq!(passkey_label("a\u{7}b"), None);
        assert!(passkey_label(&"키".repeat(PASSKEY_LABEL_MAX_CHARS)).is_some());
        assert_eq!(
            passkey_label(&"x".repeat(PASSKEY_LABEL_MAX_CHARS + 1)),
            None
        );
    }

    #[test]
    fn a_step_up_is_recent_within_its_window_and_never_from_the_future() {
        let step_up = StepUp {
            at: 1_000,
            method: StepUpMethod::Passkey,
        };
        assert!(step_up.within(1_000, 10));
        assert!(step_up.within(1_010, 10));
        assert!(!step_up.within(1_011, 10));
        assert!(!step_up.within(999, 10));
        for method in [StepUpMethod::Password, StepUpMethod::Passkey] {
            assert_eq!(method.as_str().parse::<StepUpMethod>(), Ok(method));
        }
        assert!("totp".parse::<StepUpMethod>().is_err());
        for made_by in [
            PasskeyMadeBy::Password,
            PasskeyMadeBy::Passkey,
            PasskeyMadeBy::Bootstrap,
        ] {
            assert_eq!(made_by.as_str().parse::<PasskeyMadeBy>(), Ok(made_by));
        }
        assert!("magic".parse::<PasskeyMadeBy>().is_err());
    }
}
