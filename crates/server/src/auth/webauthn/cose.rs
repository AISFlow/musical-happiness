//! A passkey's public key as COSE writes it (RFC 9052, 9053), and the check of a
//! signature by it, with aws-lc-rs: ES256 (ECDSA on P-256 with SHA-256, the key every
//! platform makes), `EdDSA` (Ed25519, some security keys) and RS256 (RSASSA-PKCS1-v1_5 with
//! SHA-256 and a key of 2048 bits or more, Windows Hello on older machines).

use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents,
    UnparsedPublicKey,
};

use super::cbor::{self, Value};

/// ES256, as COSE numbers it.
pub(crate) const ES256: i32 = -7;
/// `EdDSA`.
pub(crate) const EDDSA: i32 = -8;
/// RS256.
pub(crate) const RS256: i32 = -257;

/// The algorithms the server takes, the one it prefers first.
pub(crate) const ALGORITHMS: [i32; 3] = [ES256, EDDSA, RS256];

/// COSE's key types (`kty`) and curves (`crv`).
const KTY_OKP: i128 = 1;
const KTY_EC2: i128 = 2;
const KTY_RSA: i128 = 3;
const CRV_P256: i128 = 1;
const CRV_ED25519: i128 = 6;

/// The shortest modulus of an RSA key taken, in bytes: 2048 bits.
const RSA_MIN_MODULUS_BYTES: usize = 256;

/// A public key the server can check signatures with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PublicKey {
    /// A P-256 point, uncompressed (`04 || x || y`).
    Es256(Vec<u8>),
    /// An Ed25519 key.
    EdDsa(Vec<u8>),
    /// An RSA key, by its modulus and its exponent, big-endian.
    Rs256 { modulus: Vec<u8>, exponent: Vec<u8> },
}

/// A COSE key that is none the server takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unsupported;

impl PublicKey {
    /// The key of the COSE key `value` (a map), if it is one of the three the server
    /// takes, whole and of its algorithm.
    pub(crate) fn from_cose(value: &Value) -> Result<Self, Unsupported> {
        let int = |key: i128| value.int_entry(key).and_then(Value::as_integer);
        let bytes = |key: i128| value.int_entry(key).and_then(Value::as_bytes);
        let alg = int(3).ok_or(Unsupported)?;
        match (int(1), alg) {
            (Some(KTY_EC2), alg) if alg == i128::from(ES256) => {
                let (Some(x), Some(y)) = (bytes(-2), bytes(-3)) else {
                    return Err(Unsupported);
                };
                if int(-1) != Some(CRV_P256) || x.len() != 32 || y.len() != 32 {
                    return Err(Unsupported);
                }
                Ok(Self::Es256([&[0x04][..], x, y].concat()))
            }
            (Some(KTY_OKP), alg) if alg == i128::from(EDDSA) => match bytes(-2) {
                Some(x) if int(-1) == Some(CRV_ED25519) && x.len() == 32 => {
                    Ok(Self::EdDsa(x.to_vec()))
                }
                _ => Err(Unsupported),
            },
            (Some(KTY_RSA), alg) if alg == i128::from(RS256) => match (bytes(-1), bytes(-2)) {
                (Some(modulus), Some(exponent))
                    if modulus.len() >= RSA_MIN_MODULUS_BYTES
                        && modulus.len() <= 1024
                        && !exponent.is_empty()
                        && exponent.len() <= 8 =>
                {
                    Ok(Self::Rs256 {
                        modulus: modulus.to_vec(),
                        exponent: exponent.to_vec(),
                    })
                }
                _ => Err(Unsupported),
            },
            _ => Err(Unsupported),
        }
    }

    /// The key a passkey was stored with: its COSE key, as the authenticator wrote it.
    pub(crate) fn from_stored(cose_key: &[u8]) -> Result<Self, Unsupported> {
        Self::from_cose(&cbor::decode(cose_key).map_err(|_| Unsupported)?)
    }

    /// Its algorithm, as COSE numbers it.
    pub(crate) const fn algorithm(&self) -> i32 {
        match self {
            Self::Es256(_) => ES256,
            Self::EdDsa(_) => EDDSA,
            Self::Rs256 { .. } => RS256,
        }
    }

    /// Whether `signature` is this key's over `message`: for ES256, an ASN.1 DER
    /// signature, as WebAuthn has it.
    pub(crate) fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        match self {
            Self::Es256(point) => UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
                .verify(message, signature)
                .is_ok(),
            Self::EdDsa(key) => UnparsedPublicKey::new(&ED25519, key)
                .verify(message, signature)
                .is_ok(),
            Self::Rs256 { modulus, exponent } => RsaPublicKeyComponents {
                n: modulus.as_slice(),
                e: exponent.as_slice(),
            }
            .verify(&RSA_PKCS1_2048_8192_SHA256, message, signature)
            .is_ok(),
        }
    }
}
