use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_SHA256, RsaKeyPair};

use super::soft::{self, SoftAuthenticator};
use super::*;

const RP: &str = "fvoci.example";
const ORIGIN: &str = "https://fvoci.example";
/// A challenge, base64url, and its bytes.
const CHALLENGE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
const HANDLE: &str = "AZCSkpKSkpKSkpKSkpKSkg";

fn party() -> RelyingParty {
    RelyingParty::of_server_url("https://fvoci.example/app").expect("a relying party")
}

fn challenge_bytes() -> Vec<u8> {
    (0_u8..32).collect()
}

/// Registers `authenticator` and returns what the server keeps of it, read.
fn registered(authenticator: &mut SoftAuthenticator) -> (Made, PublicKey) {
    let registration = authenticator.register(CHALLENGE, HANDLE);
    let client_data = registration_client_data(&party(), &registration).expect("client data");
    assert_eq!(client_data.challenge, challenge_bytes());
    let made = verify_registration(&party(), &registration).expect("a passkey");
    let key = PublicKey::from_stored(&made.cose_key).expect("a key");
    (made, key)
}

fn asserted(
    authenticator: &mut SoftAuthenticator,
    key: &PublicKey,
    stored_count: u32,
) -> Result<Asserted, Refused> {
    let assertion = authenticator.assert(CHALLENGE);
    let read = read_assertion(&party(), &assertion)?;
    let stored = Stored {
        key,
        sign_count: stored_count,
        backup_eligible: authenticator.synced,
    };
    verify_assertion(&party(), &read, stored)
}

#[test]
fn the_relying_party_is_the_host_of_a_secure_server_url() {
    assert_eq!(
        RelyingParty::of_server_url("https://Board.Example.com:8443/fvoci"),
        Some(RelyingParty {
            id: "board.example.com".to_owned(),
            origin: "https://board.example.com:8443".to_owned(),
        })
    );
    assert_eq!(
        RelyingParty::of_server_url("http://localhost:23940").map(|party| party.id),
        Some("localhost".to_owned())
    );
    for url in [
        "http://board.example.com",
        "https://127.0.0.1",
        "http://127.0.0.1:8000",
        "https://[::1]:8443",
        "ftp://board.example.com",
        "",
    ] {
        assert_eq!(RelyingParty::of_server_url(url), None, "{url}");
    }
}

#[test]
fn a_passkey_is_made_and_signs_in_with_each_algorithm() {
    for mut authenticator in [
        SoftAuthenticator::new(RP, ORIGIN),
        SoftAuthenticator::ed25519(RP, ORIGIN),
    ] {
        let (made, key) = registered(&mut authenticator);
        assert_eq!(made.credential_id, authenticator.credential_id);
        assert_eq!(made.sign_count, 0);
        assert!(!made.backup_eligible && !made.backed_up);
        assert_eq!(key.algorithm(), made.algorithm);
        let first = asserted(&mut authenticator, &key, 0).expect("signed in");
        assert_eq!(first.sign_count, 1);
        assert_eq!(
            asserted(&mut authenticator, &key, 1).map(|a| a.sign_count),
            Ok(2)
        );
    }
}

#[test]
fn an_assertion_reads_its_challenge_credential_and_user_handle() {
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    registered(&mut authenticator);
    let read = read_assertion(&party(), &authenticator.assert(CHALLENGE)).expect("read");
    assert_eq!(read.client_data.challenge, challenge_bytes());
    assert_eq!(read.credential_id, authenticator.credential_id);
    assert_eq!(
        read.user_handle.as_deref(),
        Some(&authenticator.user_handle[..])
    );
}

#[test]
fn a_synced_passkey_that_counts_nothing_signs_in_every_time() {
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    authenticator.synced = true;
    authenticator.counter_step = 0;
    let (made, key) = registered(&mut authenticator);
    assert!(made.backup_eligible && made.backed_up);
    for _ in 0..3 {
        assert_eq!(
            asserted(&mut authenticator, &key, 0).map(|a| a.sign_count),
            Ok(0)
        );
    }
}

#[test]
fn a_counter_that_goes_back_or_stands_still_is_refused() {
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let (_, key) = registered(&mut authenticator);
    authenticator.sign_count = 9;
    // It writes 10; the server had 10 from a copy of the key that signed first.
    assert_eq!(
        asserted(&mut authenticator, &key, 10),
        Err(Refused::Counter)
    );
    authenticator.sign_count = 3;
    assert_eq!(asserted(&mut authenticator, &key, 7), Err(Refused::Counter));
    // A counter that stopped at 0 after counting is a copy as well.
    authenticator.sign_count = 0;
    authenticator.counter_step = 0;
    assert_eq!(asserted(&mut authenticator, &key, 7), Err(Refused::Counter));
}

#[test]
fn another_origin_or_relying_party_is_refused() {
    let mut elsewhere = SoftAuthenticator::new(RP, "https://evil.example");
    let registration = elsewhere.register(CHALLENGE, HANDLE);
    assert_eq!(
        registration_client_data(&party(), &registration),
        Err(Refused::Origin)
    );
    let mut other_party = SoftAuthenticator::new("evil.example", ORIGIN);
    let registration = other_party.register(CHALLENGE, HANDLE);
    assert_eq!(
        verify_registration(&party(), &registration),
        Err(Refused::RelyingParty)
    );
    // A passkey of the server asked for from another origin.
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let (_, key) = registered(&mut authenticator);
    "http://fvoci.example".clone_into(&mut authenticator.origin);
    assert_eq!(asserted(&mut authenticator, &key, 0), Err(Refused::Origin));
    ORIGIN.clone_into(&mut authenticator.origin);
    "fvoci.example.evil".clone_into(&mut authenticator.rp_id);
    assert_eq!(
        asserted(&mut authenticator, &key, 0),
        Err(Refused::RelyingParty)
    );
}

#[test]
fn a_person_the_authenticator_did_not_verify_is_refused() {
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    authenticator.verifies_user = false;
    let registration = authenticator.register(CHALLENGE, HANDLE);
    assert_eq!(
        verify_registration(&party(), &registration),
        Err(Refused::UserNotVerified)
    );
    authenticator.verifies_user = true;
    let (_, key) = registered(&mut authenticator);
    authenticator.verifies_user = false;
    assert_eq!(
        asserted(&mut authenticator, &key, 0),
        Err(Refused::UserNotVerified)
    );
}

#[test]
fn a_signature_of_another_key_or_over_other_data_is_refused() {
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let (_, _) = registered(&mut authenticator);
    let (_, other_key) = registered(&mut SoftAuthenticator::new(RP, ORIGIN));
    assert_eq!(
        asserted(&mut authenticator, &other_key, 0),
        Err(Refused::Signature)
    );
    // A create's client data does not sign in, nor a get's register.
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let mut assertion = authenticator.assert(CHALLENGE);
    let registration = authenticator.register(CHALLENGE, HANDLE);
    assertion.response.client_data_json = registration.response.client_data_json;
    assert_eq!(read_assertion(&party(), &assertion), Err(Refused::Ceremony));
}

#[test]
fn a_key_of_an_algorithm_not_taken_is_refused() {
    // An EC2 key on P-384 (ES384), which the server does not ask for.
    let p384 = soft::map(&[
        (soft::int(1), soft::int(2)),
        (soft::int(3), soft::int(-35)),
        (soft::int(-1), soft::int(2)),
        (soft::int(-2), soft::bytes(&[1; 48])),
        (soft::int(-3), soft::bytes(&[1; 48])),
    ]);
    assert_eq!(PublicKey::from_stored(&p384), Err(cose::Unsupported));
    // A P-256 key with a coordinate cut short.
    let short = soft::map(&[
        (soft::int(1), soft::int(2)),
        (soft::int(3), soft::int(-7)),
        (soft::int(-1), soft::int(1)),
        (soft::int(-2), soft::bytes(&[1; 31])),
        (soft::int(-3), soft::bytes(&[1; 32])),
    ]);
    assert_eq!(PublicKey::from_stored(&short), Err(cose::Unsupported));
}

#[test]
fn a_key_longer_than_the_schema_keeps_is_refused() {
    use sha2::Digest as _;
    // An ES256 key with one more entry of 2100 bytes: a key still, too long to keep.
    let key = SoftAuthenticator::new(RP, ORIGIN).cose_key();
    assert_eq!(key[0], 0xA5, "a map of five entries");
    let mut long = vec![0xA6];
    long.extend_from_slice(&key[1..]);
    long.extend(soft::int(99));
    long.extend(soft::bytes(&[0; 2100]));
    let made = |cose: &[u8]| {
        let mut bytes = sha2::Sha256::digest(RP.as_bytes()).to_vec();
        bytes.extend([0x45, 0, 0, 0, 0]);
        bytes.extend([0; 16]);
        bytes.extend([0, 16]);
        bytes.extend([7; 16]);
        bytes.extend_from_slice(cose);
        data::authenticator_data(&bytes, data::Ceremony::Create, &party())
    };
    assert!(made(&key).is_ok());
    assert!(matches!(made(&long), Err(Refused::Malformed(_))));
}

/// The modulus and the exponent of a PKCS#1 `RSAPublicKey`, as aws-lc-rs writes it.
fn rsa_parts(der: &[u8]) -> (Vec<u8>, Vec<u8>) {
    fn item(der: &[u8]) -> (&[u8], &[u8]) {
        let (length, at) = match der[1] {
            short @ 0..=0x7f => (usize::from(short), 2),
            long => {
                let width = usize::from(long & 0x7f);
                let length = der[2..2 + width]
                    .iter()
                    .fold(0, |sum, byte| (sum << 8) | usize::from(*byte));
                (length, 2 + width)
            }
        };
        (&der[at..at + length], &der[at + length..])
    }
    let (sequence, _) = item(der);
    let (modulus, rest) = item(sequence);
    let (exponent, _) = item(rest);
    let strip = |bytes: &[u8]| {
        bytes
            .iter()
            .skip_while(|byte| **byte == 0)
            .copied()
            .collect()
    };
    (strip(modulus), strip(exponent))
}

#[test]
fn an_rsa_key_of_2048_bits_verifies_its_signature() {
    let pair = RsaKeyPair::generate(KeySize::Rsa2048).expect("an RSA key");
    let (modulus, exponent) = rsa_parts(pair.public_key().as_ref());
    let cose = soft::map(&[
        (soft::int(1), soft::int(3)),
        (soft::int(3), soft::int(-257)),
        (soft::int(-1), soft::bytes(&modulus)),
        (soft::int(-2), soft::bytes(&exponent)),
    ]);
    let key = PublicKey::from_stored(&cose).expect("an RS256 key");
    assert_eq!(key.algorithm(), RS256_ALGORITHM);
    let mut signature = vec![0; pair.public_modulus_len()];
    pair.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        b"signed",
        &mut signature,
    )
    .expect("a signature");
    assert!(key.verifies(b"signed", &signature));
    assert!(!key.verifies(b"other", &signature));
}

const RS256_ALGORITHM: i32 = -257;
