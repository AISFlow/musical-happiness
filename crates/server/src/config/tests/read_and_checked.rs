//! Settings that are read from the file and from the environment and checked as they
//! are read: the security contact, the pages of the terms, and the most bytes the
//! versions of a body may take.

use super::super::*;
use super::no_env;

#[test]
fn security_contact_is_read_from_file_and_environment_and_checked() {
    let default = Configuration::parse("{}", no_env).expect("default");
    assert_eq!(default.security_contact, "");
    assert_eq!(default.security_contact().expect("valid"), None);

    let from_file = Configuration::parse(
        r#"{"security_contact": "mailto:security@example.com"}"#,
        no_env,
    )
    .expect("from file");
    assert_eq!(
        from_file
            .security_contact()
            .expect("valid")
            .expect("present")
            .as_str(),
        "mailto:security@example.com"
    );
    from_file.check().expect("accepted");

    let env = |name: &str| {
        (name == "FVOCI_SECURITY_CONTACT").then(|| "https://example.org/security".to_owned())
    };
    let from_env = Configuration::parse(
        r#"{"security_contact": "mailto:security@example.com"}"#,
        env,
    )
    .expect("from env");
    assert_eq!(from_env.security_contact, "https://example.org/security");
    from_env.check().expect("accepted");

    let invalid = Configuration::parse(r#"{"security_contact": "security@example.com"}"#, no_env)
        .expect("parsed as string");
    let error = invalid.check().expect_err("bare email must be refused");
    assert!(
        error.to_string().contains("security_contact"),
        "error names the key: {error}"
    );
}

#[test]
fn the_pages_of_the_terms_are_read_from_file_and_environment_and_checked() {
    let (default, _) = Configuration::parse("{}", no_env)
        .expect("default")
        .check()
        .expect("no page is accepted");
    assert!(default.legal().terms.is_none() && default.legal().privacy.is_none());

    let env = |name: &str| match name {
        "FVOCI_TERMS_URL" => Some("https://fvoci.example/terms".to_owned()),
        "FVOCI_ALLOW_HWP_VIEWER" => Some("off".to_owned()),
        _ => None,
    };
    let config = Configuration::parse(
        r#"{"terms_url": "/terms-of-old", "privacy_url": "/privacy", "allow_hwp_viewer": true}"#,
        env,
    )
    .expect("from file and env");
    assert!(
        !config.legal.allow_hwp_viewer,
        "the environment's switch wins"
    );
    let (settings, _) = config.check().expect("accepted");
    let page = |url: Option<&LegalUrl>| url.map(LegalUrl::as_str).map(str::to_owned);
    assert_eq!(
        page(settings.legal().terms.as_ref()).as_deref(),
        Some("https://fvoci.example/terms"),
        "the environment's page wins over the file's"
    );
    assert_eq!(
        page(settings.legal().privacy.as_ref()).as_deref(),
        Some("/privacy")
    );

    let invalid = Configuration::parse(r#"{"privacy_url": "//evil.example"}"#, no_env)
        .expect("parsed as string");
    let error = invalid.check().expect_err("another site is refused");
    assert!(
        error.to_string().contains("privacy_url"),
        "error names the key: {error}"
    );
}

#[test]
fn body_versions_max_bytes_is_read_from_file_and_environment_and_checked() {
    let default = Configuration::parse("{}", no_env).expect("default");
    assert_eq!(
        default.collab.body_versions_max_bytes,
        fvoci_store::DEFAULT_BODY_VERSIONS_MAX_BYTES
    );

    let from_file =
        Configuration::parse(r#"{"body_versions_max_bytes": 1048576}"#, no_env).expect("from file");
    assert_eq!(from_file.collab.body_versions_max_bytes, 1_048_576);
    from_file.check().expect("accepted");

    let env = |name: &str| (name == "FVOCI_BODY_VERSIONS_MAX_BYTES").then(|| "2097152".to_owned());
    let from_env =
        Configuration::parse(r#"{"body_versions_max_bytes": 1048576}"#, env).expect("from env");
    assert_eq!(from_env.collab.body_versions_max_bytes, 2_097_152);
    from_env.check().expect("accepted");

    let max_str = u64::MAX.to_string();
    let env_max = |name: &str| (name == "FVOCI_BODY_VERSIONS_MAX_BYTES").then(|| max_str.clone());
    let from_env_max = Configuration::parse("{}", env_max).expect("u64::MAX from env");
    assert_eq!(from_env_max.collab.body_versions_max_bytes, u64::MAX);
    from_env_max.check().expect("u64::MAX accepted");

    let env_zero = |name: &str| (name == "FVOCI_BODY_VERSIONS_MAX_BYTES").then(|| "0".to_owned());
    let zero_env = Configuration::parse("{}", env_zero).expect("parsed zero");
    assert!(
        zero_env
            .check()
            .expect_err("zero from env refused")
            .to_string()
            .contains("body_versions_max_bytes"),
        "env zero error names key"
    );

    for bad in ["-1", "not-a-number"] {
        let env_bad =
            |name: &str| (name == "FVOCI_BODY_VERSIONS_MAX_BYTES").then(|| bad.to_owned());
        assert!(
            Configuration::parse("{}", env_bad).is_err(),
            "env {bad:?} must be refused"
        );
    }

    let zero = Configuration::parse(r#"{"body_versions_max_bytes": 0}"#, no_env).expect("parsed");
    let error = zero.check().expect_err("zero must be refused");
    assert!(
        error.to_string().contains("body_versions_max_bytes"),
        "error names the key: {error}"
    );
}
