//! What the browser and the authenticator sign: the client data (WebAuthn Level 3,
//! 5.8.1) and the authenticator data (6.1), read and held to the server.

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use super::cbor::{self, Value};
use super::cose::PublicKey;
use super::{Refused, RelyingParty};

/// The most bytes of a credential's COSE key kept, as the schema holds them
/// (`user_passkeys.public_key`): an RSA key of 8192 bits takes about half.
const MAX_COSE_KEY_BYTES: usize = 2048;

/// The most bytes of client data taken.
const MAX_CLIENT_DATA_BYTES: usize = 4096;

/// The flags of the authenticator data.
const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const BACKUP_ELIGIBLE: u8 = 0x08;
const BACKED_UP: u8 = 0x10;
const ATTESTED: u8 = 0x40;
const EXTENSIONS: u8 = 0x80;

/// Which ceremony client data is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ceremony {
    /// `navigator.credentials.create()`.
    Create,
    /// `navigator.credentials.get()`.
    Get,
}

impl Ceremony {
    const fn kind(self) -> &'static str {
        match self {
            Self::Create => "webauthn.create",
            Self::Get => "webauthn.get",
        }
    }
}

/// The members of the client data that are checked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientDataJson {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: Option<bool>,
}

/// Client data that is of the ceremony and of the server: its challenge, which the
/// caller takes from those it gave out, and the digest the authenticator signed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClientData {
    /// The challenge it answers.
    pub(crate) challenge: Vec<u8>,
    /// Its SHA-256.
    pub(crate) digest: [u8; 32],
}

/// Reads `bytes` as client data of the `ceremony` on a page of the server's own origin,
/// in no frame of another.
pub(crate) fn client_data(
    bytes: &[u8],
    ceremony: Ceremony,
    party: &RelyingParty,
) -> Result<ClientData, Refused> {
    if bytes.len() > MAX_CLIENT_DATA_BYTES {
        return Err(Refused::Malformed("client data"));
    }
    let read: ClientDataJson =
        serde_json::from_slice(bytes).map_err(|_| Refused::Malformed("client data"))?;
    if read.kind != ceremony.kind() {
        return Err(Refused::Ceremony);
    }
    if read.origin != party.origin || read.cross_origin == Some(true) {
        return Err(Refused::Origin);
    }
    let challenge = super::decode(&read.challenge, "challenge")?;
    Ok(ClientData {
        challenge,
        digest: Sha256::digest(bytes).into(),
    })
}

/// A credential the authenticator data of a registration attests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attested {
    /// The credential's identifier.
    pub(crate) credential_id: Vec<u8>,
    /// Its public key, as the authenticator wrote it.
    pub(crate) cose_key: Vec<u8>,
    /// The same, read.
    pub(crate) key: PublicKey,
}

/// Authenticator data held to the server, its person present and verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthenticatorData {
    /// Its signature counter.
    pub(crate) sign_count: u32,
    /// Whether the credential may be copied to other devices.
    pub(crate) backup_eligible: bool,
    /// Whether it was.
    pub(crate) backed_up: bool,
    /// The credential it attests: for a registration, and only then.
    pub(crate) attested: Option<Attested>,
}

/// Reads `bytes` as authenticator data for the server's relying party: of its host,
/// with its person present and verified, a backup state only where one may be, a
/// credential attested where `ceremony` makes one and only there, and nothing after
/// what the flags say it holds.
pub(crate) fn authenticator_data(
    bytes: &[u8],
    ceremony: Ceremony,
    party: &RelyingParty,
) -> Result<AuthenticatorData, Refused> {
    let malformed = || Refused::Malformed("authenticator data");
    let (head, rest) = bytes.split_at_checked(37).ok_or_else(malformed)?;
    let (rp_id_hash, rest_of_head) = head.split_at(32);
    if rp_id_hash != Sha256::digest(party.id.as_bytes()).as_slice() {
        return Err(Refused::RelyingParty);
    }
    let flags = rest_of_head[0];
    let sign_count = u32::from_be_bytes(rest_of_head[1..5].try_into().map_err(|_| malformed())?);
    if flags & USER_PRESENT == 0 || flags & USER_VERIFIED == 0 {
        return Err(Refused::UserNotVerified);
    }
    let backup_eligible = flags & BACKUP_ELIGIBLE != 0;
    let backed_up = flags & BACKED_UP != 0;
    if backed_up && !backup_eligible {
        return Err(malformed());
    }
    let attests = flags & ATTESTED != 0;
    if attests != (ceremony == Ceremony::Create) {
        return Err(malformed());
    }
    let (attested, rest) = if attests {
        let (attested, used) = attested_credential(rest)?;
        (Some(attested), &rest[used..])
    } else {
        (None, rest)
    };
    let has_extensions = flags & EXTENSIONS != 0;
    match (has_extensions, rest.is_empty()) {
        (false, true) => {}
        (true, false) => match cbor::decode(rest) {
            Ok(Value::Map(_)) => {}
            _ => return Err(malformed()),
        },
        _ => return Err(malformed()),
    }
    Ok(AuthenticatorData {
        sign_count,
        backup_eligible,
        backed_up,
        attested,
    })
}

/// Reads the attested credential data `bytes` begin with (6.5.2): the authenticator's
/// AAGUID, the credential's identifier and its COSE key. Says how many bytes it took.
fn attested_credential(bytes: &[u8]) -> Result<(Attested, usize), Refused> {
    let malformed = || Refused::Malformed("attested credential data");
    let (_aaguid, rest) = bytes.split_at_checked(16).ok_or_else(malformed)?;
    let (length, rest) = rest.split_at_checked(2).ok_or_else(malformed)?;
    let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
    if length == 0 || length > 1023 {
        return Err(malformed());
    }
    let (credential_id, rest) = rest.split_at_checked(length).ok_or_else(malformed)?;
    let (value, used) = cbor::decode_prefix(rest).map_err(|_| malformed())?;
    if used > MAX_COSE_KEY_BYTES {
        return Err(malformed());
    }
    let key = PublicKey::from_cose(&value).map_err(|_| Refused::Algorithm)?;
    let attested = Attested {
        credential_id: credential_id.to_vec(),
        cose_key: rest[..used].to_vec(),
        key,
    };
    Ok((attested, 16 + 2 + length + used))
}
