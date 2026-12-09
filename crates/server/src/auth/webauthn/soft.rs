//! A software authenticator for the tests: it makes passkeys and answers challenges as
//! a platform authenticator or a security key does, with keys of aws-lc-rs, and can be
//! told to answer wrongly (another origin, another relying party, no verified person, a
//! counter that goes back) so that the server's refusals are seen.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair as _,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fvoci_model::passkey::{
    PasskeyAssertion, PasskeyAssertionResponse, PasskeyAttestationResponse, PasskeyRegistration,
};
use sha2::{Digest as _, Sha256};

/// The key an authenticator signs with.
#[derive(Debug)]
enum SigningKey {
    Es256(EcdsaKeyPair),
    EdDsa(Ed25519KeyPair),
}

/// A software authenticator holding one passkey.
#[derive(Debug)]
pub struct SoftAuthenticator {
    key: SigningKey,
    /// The credential's identifier.
    pub credential_id: Vec<u8>,
    /// The user handle it was made with, once it was.
    pub user_handle: Vec<u8>,
    /// The RP ID it signs for: its hash heads the authenticator data.
    pub rp_id: String,
    /// The origin it writes in the client data.
    pub origin: String,
    /// Its signature counter: what it wrote last.
    pub sign_count: u32,
    /// How much the counter moves with each signature: 0 for a synced passkey.
    pub counter_step: u32,
    /// Whether it says it verified its person.
    pub verifies_user: bool,
    /// Whether it says the passkey may be, and is, copied to other devices.
    pub synced: bool,
}

impl SoftAuthenticator {
    /// One with a P-256 key (ES256), for `rp_id` at `origin`, that counts.
    ///
    /// # Panics
    ///
    /// Panics if no key can be made.
    #[must_use]
    pub fn new(rp_id: &str, origin: &str) -> Self {
        let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).expect("a P-256 key");
        Self::with(SigningKey::Es256(key), rp_id, origin)
    }

    /// One with an Ed25519 key (`EdDSA`), as some security keys have.
    ///
    /// # Panics
    ///
    /// Panics if no key can be made.
    #[must_use]
    pub fn ed25519(rp_id: &str, origin: &str) -> Self {
        let key = Ed25519KeyPair::generate().expect("an Ed25519 key");
        Self::with(SigningKey::EdDsa(key), rp_id, origin)
    }

    fn with(key: SigningKey, rp_id: &str, origin: &str) -> Self {
        let mut credential_id = vec![0_u8; 32];
        getrandom::fill(&mut credential_id).expect("random bytes");
        Self {
            key,
            credential_id,
            user_handle: Vec::new(),
            rp_id: rp_id.to_owned(),
            origin: origin.to_owned(),
            sign_count: 0,
            counter_step: 1,
            verifies_user: true,
            synced: false,
        }
    }

    /// The credential's identifier, base64url.
    #[must_use]
    pub fn id(&self) -> String {
        URL_SAFE_NO_PAD.encode(&self.credential_id)
    }

    /// Its public key, as COSE writes it.
    #[must_use]
    pub fn cose_key(&self) -> Vec<u8> {
        match &self.key {
            SigningKey::Es256(key) => {
                let point = key.public_key().as_ref();
                map(&[
                    (int(1), int(2)),
                    (int(3), int(-7)),
                    (int(-1), int(1)),
                    (int(-2), bytes(&point[1..33])),
                    (int(-3), bytes(&point[33..65])),
                ])
            }
            SigningKey::EdDsa(key) => map(&[
                (int(1), int(1)),
                (int(3), int(-8)),
                (int(-1), int(6)),
                (int(-2), bytes(key.public_key().as_ref())),
            ]),
        }
    }

    /// Answers `navigator.credentials.create()` with the base64url `challenge` and
    /// `user_handle` of the options.
    ///
    /// # Panics
    ///
    /// Panics if the options are not base64url.
    pub fn register(&mut self, challenge: &str, user_handle: &str) -> PasskeyRegistration {
        self.user_handle = URL_SAFE_NO_PAD.decode(user_handle).expect("a user handle");
        let client_data = self.client_data("webauthn.create", challenge);
        let id_length = u16::try_from(self.credential_id.len()).expect("a short identifier");
        let attested = [
            &[0_u8; 16][..],
            &id_length.to_be_bytes(),
            &self.credential_id,
            &self.cose_key(),
        ]
        .concat();
        let auth_data = [self.data_head(0x40), attested].concat();
        let object = map(&[
            (text("fmt"), text("none")),
            (text("attStmt"), map(&[])),
            (text("authData"), bytes(&auth_data)),
        ]);
        PasskeyRegistration {
            id: self.id(),
            raw_id: self.id(),
            kind: "public-key".to_owned(),
            response: PasskeyAttestationResponse {
                client_data_json: URL_SAFE_NO_PAD.encode(client_data),
                attestation_object: URL_SAFE_NO_PAD.encode(object),
                transports: vec!["internal".to_owned()],
            },
        }
    }

    /// Answers `navigator.credentials.get()` with the base64url `challenge`, moving the
    /// counter on.
    ///
    /// # Panics
    ///
    /// Panics if the key signs nothing.
    pub fn assert(&mut self, challenge: &str) -> PasskeyAssertion {
        self.sign_count = self.sign_count.wrapping_add(self.counter_step);
        let client_data = self.client_data("webauthn.get", challenge);
        let auth_data = self.data_head(0);
        let signed = [auth_data.as_slice(), &Sha256::digest(&client_data)].concat();
        let signature = match &self.key {
            SigningKey::Es256(key) => key
                .sign(&SystemRandom::new(), &signed)
                .expect("a signature")
                .as_ref()
                .to_vec(),
            SigningKey::EdDsa(key) => key.sign(&signed).as_ref().to_vec(),
        };
        PasskeyAssertion {
            id: self.id(),
            raw_id: self.id(),
            kind: "public-key".to_owned(),
            response: PasskeyAssertionResponse {
                client_data_json: URL_SAFE_NO_PAD.encode(client_data),
                authenticator_data: URL_SAFE_NO_PAD.encode(auth_data),
                signature: URL_SAFE_NO_PAD.encode(signature),
                user_handle: Some(URL_SAFE_NO_PAD.encode(&self.user_handle)),
            },
        }
    }

    fn client_data(&self, kind: &str, challenge: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "type": kind,
            "challenge": challenge,
            "origin": self.origin,
            "crossOrigin": false,
        }))
        .expect("JSON")
    }

    /// The RP ID's hash, the flags (with `more` of its own) and the counter.
    fn data_head(&self, more: u8) -> Vec<u8> {
        let mut flags = 0x01 | more;
        if self.verifies_user {
            flags |= 0x04;
        }
        if self.synced {
            flags |= 0x08 | 0x10;
        }
        [
            Sha256::digest(self.rp_id.as_bytes()).as_slice(),
            &[flags],
            &self.sign_count.to_be_bytes(),
        ]
        .concat()
    }
}

/// The head of a CBOR item of the `major` type with the argument `value`.
fn head(major: u8, value: u64) -> Vec<u8> {
    let major = major << 5;
    match value {
        0..=23 => vec![major | u8::try_from(value).unwrap_or_default()],
        24..=0xff => vec![major | 0x18, u8::try_from(value).unwrap_or_default()],
        0x100..=0xffff => [
            &[major | 0x19][..],
            &u16::try_from(value).unwrap_or_default().to_be_bytes(),
        ]
        .concat(),
        _ => [&[major | 0x1b][..], &value.to_be_bytes()].concat(),
    }
}

/// A CBOR integer.
#[must_use]
pub fn int(value: i64) -> Vec<u8> {
    if value >= 0 {
        head(0, value.unsigned_abs())
    } else {
        head(1, (-1 - value).unsigned_abs())
    }
}

/// A CBOR byte string.
#[must_use]
pub fn bytes(value: &[u8]) -> Vec<u8> {
    [
        head(2, u64::try_from(value.len()).unwrap_or(u64::MAX)),
        value.to_vec(),
    ]
    .concat()
}

/// A CBOR text string.
#[must_use]
pub fn text(value: &str) -> Vec<u8> {
    [
        head(3, u64::try_from(value.len()).unwrap_or(u64::MAX)),
        value.as_bytes().to_vec(),
    ]
    .concat()
}

/// A CBOR map of the encoded `entries`.
#[must_use]
pub fn map(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut encoded = head(5, u64::try_from(entries.len()).unwrap_or(u64::MAX));
    for (key, value) in entries {
        encoded.extend_from_slice(key);
        encoded.extend_from_slice(value);
    }
    encoded
}
