//! WebAuthn (Level 3) as the server's relying party holds it, written over aws-lc-rs and
//! a bounded CBOR reader, with no crate of its own: making a passkey (registration) and
//! answering a challenge with one (an assertion, to sign in or to step up).
//!
//! The server is the relying party of its `server_url`: the host is its identifier (the
//! RP ID), and the origin the one pages the ceremonies come from. Browsers make passkeys
//! for an `https` origin with a host name, and for `http://localhost`; a server at
//! another address has none ([`RelyingParty::of_server_url`]).
//!
//! What is asked: the person verified by the authenticator (`userVerification:
//! "required"`), a discoverable credential (`residentKey: "required"`), and no
//! attestation (`attestation: "none"`): who made the authenticator is not checked, and
//! an attestation statement that comes all the same is not read. The challenge is the
//! caller's to take from those it gave out, once, before anything else is checked
//! (the `challenge` of the client data it signed).

mod cbor;
mod cose;
mod data;
#[cfg(any(test, feature = "test-util"))]
pub mod soft;
#[cfg(test)]
mod tests;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use fvoci_model::passkey::{PasskeyAssertion, PasskeyRegistration};

pub(crate) use cose::{ALGORITHMS, PublicKey};
pub(crate) use data::{Ceremony, ClientData};

use super::token::origin_of;

/// Base64url, with or without its padding: what browsers and their libraries send.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// The most bytes of an attestation object, an authenticator data or a signature taken.
const MAX_BINARY_BYTES: usize = 16 * 1024;

/// Why a ceremony's answer is refused. The API answers every one alike
/// (`passkey_refused`); this is for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refused {
    /// A member is missing, too long, or not what it is written as.
    #[error("the {0} is malformed")]
    Malformed(&'static str),
    /// The client data is of the other ceremony.
    #[error("the client data is of another ceremony")]
    Ceremony,
    /// The page the ceremony came from is not of the server's origin, or is in a frame
    /// of another.
    #[error("the ceremony came from another origin")]
    Origin,
    /// The authenticator data is for another relying party.
    #[error("the authenticator data is for another relying party")]
    RelyingParty,
    /// The authenticator did not verify its person.
    #[error("the authenticator did not verify its person")]
    UserNotVerified,
    /// The key is of none of the algorithms taken.
    #[error("the key is of an algorithm that is not taken")]
    Algorithm,
    /// The signature is not the key's.
    #[error("the signature is not the passkey's")]
    Signature,
    /// The signature counter went back or stood still where it counts: the passkey may
    /// have been copied.
    #[error("the signature counter did not move forward")]
    Counter,
}

/// The server as the relying party of its ceremonies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelyingParty {
    /// The RP ID: the host of `server_url`.
    pub id: String,
    /// The origin of `server_url`, as browsers write it in client data.
    pub origin: String,
}

impl RelyingParty {
    /// The relying party of `server_url`, if browsers make passkeys for it: an `https`
    /// URL whose host is a name and no IP address, or `http://localhost`.
    #[must_use]
    pub fn of_server_url(server_url: &str) -> Option<Self> {
        let origin = origin_of(server_url)?;
        let (scheme, authority) = origin.split_once("://")?;
        // An IPv6 address is written in brackets; it is no name either.
        if authority.starts_with('[') {
            return None;
        }
        let host = authority.split(':').next()?.to_ascii_lowercase();
        let is_address = host.parse::<std::net::Ipv4Addr>().is_ok();
        let taken = match scheme {
            "https" => !is_address && host.contains(|c: char| c.is_ascii_alphabetic()),
            "http" => host == "localhost",
            _ => false,
        };
        taken.then_some(Self { id: host, origin })
    }
}

/// Decodes the base64url `text` of the member `what`, refusing what is too long.
fn decode(text: &str, what: &'static str) -> Result<Vec<u8>, Refused> {
    if text.len() > MAX_BINARY_BYTES.div_ceil(3) * 4 {
        return Err(Refused::Malformed(what));
    }
    LENIENT.decode(text).map_err(|_| Refused::Malformed(what))
}

/// Encodes `bytes` as base64url without padding, as the options are written.
pub(crate) fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A passkey a registration made, held to the server and the challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    /// The credential's identifier.
    pub(crate) credential_id: Vec<u8>,
    /// Its COSE public key, as the authenticator wrote it.
    pub(crate) cose_key: Vec<u8>,
    /// Its algorithm.
    pub(crate) algorithm: i32,
    /// Its signature counter.
    pub(crate) sign_count: u32,
    /// Whether it may be copied to other devices.
    pub(crate) backup_eligible: bool,
    /// Whether it was.
    pub(crate) backed_up: bool,
}

/// The client data of a registration, read for its challenge before anything else.
///
/// # Errors
///
/// Refuses client data that is malformed, of another ceremony, or of another origin.
pub(crate) fn registration_client_data(
    party: &RelyingParty,
    registration: &PasskeyRegistration,
) -> Result<ClientData, Refused> {
    let bytes = decode(&registration.response.client_data_json, "client data")?;
    data::client_data(&bytes, Ceremony::Create, party)
}

/// Checks a registration whose challenge the caller took (`client_data`): of a
/// `public-key` credential whose identifier is the one it attests, for the server, with
/// its person verified, and a key of an algorithm the server takes.
///
/// # Errors
///
/// Refuses what is malformed, for another relying party, unverified, or of a key that
/// is not taken.
pub(crate) fn verify_registration(
    party: &RelyingParty,
    registration: &PasskeyRegistration,
) -> Result<Made, Refused> {
    if registration.kind != "public-key" {
        return Err(Refused::Malformed("credential type"));
    }
    let raw_id = decode(&registration.raw_id, "credential identifier")?;
    let object = decode(
        &registration.response.attestation_object,
        "attestation object",
    )?;
    let object = cbor::decode(&object).map_err(|_| Refused::Malformed("attestation object"))?;
    let (Some(_format), Some(auth_data)) = (
        object.text_entry("fmt").and_then(cbor::Value::as_text),
        object
            .text_entry("authData")
            .and_then(cbor::Value::as_bytes),
    ) else {
        return Err(Refused::Malformed("attestation object"));
    };
    let read = data::authenticator_data(auth_data, Ceremony::Create, party)?;
    let attested = read
        .attested
        .ok_or(Refused::Malformed("authenticator data"))?;
    if attested.credential_id != raw_id || decode(&registration.id, "credential id")? != raw_id {
        return Err(Refused::Malformed("credential identifier"));
    }
    Ok(Made {
        credential_id: attested.credential_id,
        algorithm: attested.key.algorithm(),
        cose_key: attested.cose_key,
        sign_count: read.sign_count,
        backup_eligible: read.backup_eligible,
        backed_up: read.backed_up,
    })
}

/// An assertion, decoded and its client data held to the server: the challenge it
/// answers, and the credential and user handle it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadAssertion {
    /// The client data, its challenge for the caller to take.
    pub(crate) client_data: ClientData,
    /// The credential's identifier.
    pub(crate) credential_id: Vec<u8>,
    /// The user handle the passkey was made with, if the authenticator gave it.
    pub(crate) user_handle: Option<Vec<u8>>,
    authenticator_data: Vec<u8>,
    signature: Vec<u8>,
}

/// Reads an assertion: decodes it, and holds its client data to the server.
///
/// # Errors
///
/// Refuses what is malformed, of another ceremony or of another origin.
pub(crate) fn read_assertion(
    party: &RelyingParty,
    assertion: &PasskeyAssertion,
) -> Result<ReadAssertion, Refused> {
    if assertion.kind != "public-key" {
        return Err(Refused::Malformed("credential type"));
    }
    let credential_id = decode(&assertion.raw_id, "credential identifier")?;
    if credential_id.is_empty()
        || credential_id.len() > 1023
        || decode(&assertion.id, "credential id")? != credential_id
    {
        return Err(Refused::Malformed("credential identifier"));
    }
    let response = &assertion.response;
    let client_data = decode(&response.client_data_json, "client data")?;
    Ok(ReadAssertion {
        client_data: data::client_data(&client_data, Ceremony::Get, party)?,
        credential_id,
        user_handle: response
            .user_handle
            .as_deref()
            .filter(|handle| !handle.is_empty())
            .map(|handle| decode(handle, "user handle"))
            .transpose()?,
        authenticator_data: decode(&response.authenticator_data, "authenticator data")?,
        signature: decode(&response.signature, "signature")?,
    })
}

/// What an assertion that holds says of its passkey now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asserted {
    /// Its signature counter.
    pub(crate) sign_count: u32,
    /// Whether it is copied to other devices now.
    pub(crate) backed_up: bool,
}

/// A passkey as it was stored, for an assertion to be checked against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored<'a> {
    /// Its public key.
    pub(crate) key: &'a PublicKey,
    /// Its signature counter, as the last assertion left it.
    pub(crate) sign_count: u32,
    /// Whether it may be copied to other devices: fixed when it was made.
    pub(crate) backup_eligible: bool,
}

/// Checks a read assertion against its `stored` passkey: the authenticator data is for
/// the server, its person present and verified, the passkey as eligible for backup as it
/// was made, the signature the key's over the data and the client data's digest, and the
/// counter moved forward where either the stored or the new one counts (a synced
/// passkey sends 0 for ever).
///
/// # Errors
///
/// Refuses data that is malformed or for another relying party, an unverified person, a
/// signature that is not the key's, and a counter that did not move forward.
pub(crate) fn verify_assertion(
    party: &RelyingParty,
    read: &ReadAssertion,
    stored: Stored<'_>,
) -> Result<Asserted, Refused> {
    let data = data::authenticator_data(&read.authenticator_data, Ceremony::Get, party)?;
    if data.backup_eligible != stored.backup_eligible {
        return Err(Refused::Malformed("backup eligibility"));
    }
    let signed = [read.authenticator_data.as_slice(), &read.client_data.digest].concat();
    if !stored.key.verifies(&signed, &read.signature) {
        return Err(Refused::Signature);
    }
    let stored_count = stored.sign_count;
    if (stored_count != 0 || data.sign_count != 0) && data.sign_count <= stored_count {
        return Err(Refused::Counter);
    }
    Ok(Asserted {
        sign_count: data.sign_count,
        backed_up: data.backed_up,
    })
}
