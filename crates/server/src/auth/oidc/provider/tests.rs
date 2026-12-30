use super::*;

#[test]
fn form_encoding_leaves_the_unreserved_characters_and_escapes_the_rest() {
    assert_eq!(form_encode("abc-._*09"), "abc-._*09");
    assert_eq!(form_encode("a b:c/d%é"), "a+b%3Ac%2Fd%25%C3%A9");
}

#[test]
fn basic_authentication_is_used_unless_the_provider_takes_post_only() {
    let with = |methods: Option<&[&str]>| Discovery {
        issuer: String::new(),
        authorization_endpoint: String::new(),
        token_endpoint: String::new(),
        jwks_uri: String::new(),
        token_endpoint_auth_methods_supported: methods
            .map(|methods| methods.iter().map(|method| (*method).to_owned()).collect()),
        authorization_response_iss_parameter_supported: false,
    };
    assert!(takes_basic(&with(None)));
    assert!(takes_basic(&with(Some(&["client_secret_basic"]))));
    assert!(takes_basic(&with(Some(&[
        "client_secret_post",
        "client_secret_basic"
    ]))));
    assert!(!takes_basic(&with(Some(&["client_secret_post"]))));
    assert!(takes_basic(&with(Some(&["private_key_jwt"]))));
}

#[test]
fn without_a_key_identifier_the_one_key_of_the_algorithm_s_kind_signs() {
    let keys =
        |json: serde_json::Value| -> Keys { Keys(serde_json::from_value(json).expect("keys")) };
    let rsa = serde_json::json!({ "kty": "RSA", "n": "sXch", "e": "AQAB" });
    let ec = serde_json::json!({
        "kty": "EC", "crv": "P-256",
        "x": "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU",
        "y": "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0",
    });
    let both = keys(serde_json::json!([rsa, ec]));
    assert!(matches!(
        signing_key(&both, Algorithm::RS256, None),
        Ok(key) if matches!(key.algorithm, AlgorithmParameters::RSA(_))
    ));
    assert!(matches!(
        signing_key(&both, Algorithm::ES256, None),
        Ok(key) if matches!(key.algorithm, AlgorithmParameters::EllipticCurve(_))
    ));
    assert!(
        signing_key(&both, Algorithm::EdDSA, None).is_err(),
        "no such key"
    );
    let two_rsa = keys(serde_json::json!([rsa, rsa]));
    assert!(
        signing_key(&two_rsa, Algorithm::RS256, None).is_err(),
        "which of two is not guessed"
    );
}

#[test]
fn a_token_that_is_not_signed_with_an_allowed_algorithm_is_refused_before_any_key() {
    use base64::Engine as _;
    let encode = |json: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
    let expected = Expected {
        issuer: "https://idp.example.com",
        client_id: "client",
        nonce: "n",
    };
    for header in [
        r#"{"alg":"none"}"#,
        r#"{"alg":"HS256"}"#,
        r#"{"alg":"None"}"#,
    ] {
        let token = format!("{}.{}.", encode(header), encode(r#"{"sub":"x"}"#));
        let refused = verify_id_token(&token, &Keys::default(), expected).expect_err(header);
        assert!(
            matches!(
                refused,
                ProviderError::InvalidIdToken("algorithm not allowed" | "unreadable header")
            ),
            "{header}: {refused}"
        );
    }
}

fn ed25519_test_keypair() -> (jsonwebtoken::EncodingKey, Keys) {
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair as _};
    use base64::Engine as _;

    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&aws_lc_rs::rand::SystemRandom::new())
        .expect("ed25519 keypair");
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse ed25519 pkcs8");
    let public_x =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());
    let jwk: Jwk = serde_json::from_value(serde_json::json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "use": "sig",
        "alg": "EdDSA",
        "kid": "k1",
        "x": public_x,
    }))
    .expect("valid Ed25519 JWK");
    let encoding = jsonwebtoken::EncodingKey::from_ed_der(pkcs8.as_ref());
    (encoding, Keys(vec![jwk]))
}

fn sign_ed25519(encoding: &jsonwebtoken::EncodingKey, claims: &serde_json::Value) -> String {
    let mut header = jsonwebtoken::Header::new(Algorithm::EdDSA);
    header.kid = Some("k1".to_owned());
    jsonwebtoken::encode(&header, claims, encoding).expect("signed JWT")
}

fn future_exp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after epoch")
        .as_secs()
        + 3600
}

#[test]
fn verify_id_token_rejects_u0000_in_subject() {
    let (encoding, keys) = ed25519_test_keypair();
    let expected = Expected {
        issuer: "https://idp.example.com",
        client_id: "fvoci-client",
        nonce: "nonce-1",
    };
    let token = sign_ed25519(
        &encoding,
        &serde_json::json!({
            "iss": expected.issuer,
            "aud": expected.client_id,
            "nonce": expected.nonce,
            "exp": future_exp(),
            "sub": "user\u{0000}id",
            "email": "clean@example.com",
        }),
    );
    let err = verify_id_token(&token, &keys, expected).expect_err("U+0000 in sub rejected");
    assert_eq!(err, ProviderError::InvalidIdToken("subject holds U+0000"));
}

#[test]
fn verify_id_token_strips_u0000_from_optional_claims_and_keeps_clean_ones() {
    let (encoding, keys) = ed25519_test_keypair();
    let expected = Expected {
        issuer: "https://idp.example.com",
        client_id: "fvoci-client",
        nonce: "nonce-2",
    };
    let token = sign_ed25519(
        &encoding,
        &serde_json::json!({
            "iss": expected.issuer,
            "aud": expected.client_id,
            "nonce": expected.nonce,
            "exp": future_exp(),
            "sub": "clean-subject",
            "email": "bad\u{0000}@example.com",
            "email_verified": true,
            "name": "Bad\u{0000}Name",
            "given_name": "Bad\u{0000}Given",
            "family_name": "Bad\u{0000}Family",
            "preferred_username": "bad\u{0000}user",
        }),
    );
    let claims = verify_id_token(&token, &keys, expected).expect("valid token");
    assert_eq!(claims.subject, "clean-subject");
    assert_eq!(claims.email, None);
    assert_eq!(claims.name, None);
    assert_eq!(claims.given_name, None);
    assert_eq!(claims.family_name, None);
    assert_eq!(claims.preferred_username, None);

    let clean_token = sign_ed25519(
        &encoding,
        &serde_json::json!({
            "iss": expected.issuer,
            "aud": expected.client_id,
            "nonce": expected.nonce,
            "exp": future_exp(),
            "sub": "clean-subject",
            "email": "alice@example.com",
            "email_verified": true,
            "name": "Alice Kim",
            "given_name": "Alice",
            "family_name": "Kim",
            "preferred_username": "alice",
        }),
    );
    let clean = verify_id_token(&clean_token, &keys, expected).expect("clean claims kept");
    assert_eq!(clean.email.as_deref(), Some("alice@example.com"));
    assert_eq!(clean.name.as_deref(), Some("Alice Kim"));
    assert_eq!(clean.given_name.as_deref(), Some("Alice"));
    assert_eq!(clean.family_name.as_deref(), Some("Kim"));
    assert_eq!(clean.preferred_username.as_deref(), Some("alice"));
}
