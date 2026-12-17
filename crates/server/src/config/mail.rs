//! Which way mail leaves by (`mail_transport`), and the keys of the mail providers'
//! HTTP APIs. Secrets never appear in diagnostics, and a key of a way that is not the
//! chosen one is refused rather than passed over.

mod providers;
mod settings;

pub(super) use settings::loopback_address;
pub use settings::{
    CloudflareKeys, MailSettings, MailTransport, OciKeys, Secret, SesKeys, Way, is_loopback_url,
};

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 14] = [
    ("email_verification", super::EnvKind::Flag),
    ("mail_transport", super::EnvKind::Text),
    ("mail_api_endpoint", super::EnvKind::Text),
    ("cloudflare_account_id", super::EnvKind::Text),
    ("cloudflare_api_token", super::EnvKind::Text),
    ("ses_region", super::EnvKind::Text),
    ("ses_access_key_id", super::EnvKind::Text),
    ("ses_secret_access_key", super::EnvKind::Text),
    ("oci_region", super::EnvKind::Text),
    ("oci_tenancy", super::EnvKind::Text),
    ("oci_user", super::EnvKind::Text),
    ("oci_fingerprint", super::EnvKind::Text),
    ("oci_private_key_file", super::EnvKind::Text),
    ("oci_compartment", super::EnvKind::Text),
];

/// The keys whose values are secrets: a value of the wrong type is refused without
/// the error repeating it.
pub(super) const SECRET_KEYS: [&str; 2] = ["cloudflare_api_token", "ses_secret_access_key"];

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::{Value, json};

    use super::*;
    use crate::config::Configuration;

    const TOKEN: &str = "private-cloudflare-token-0123456789";

    /// The configuration of `keys`, checked with `FVOCI_SECRET_KEY` set: the error's
    /// text, or the way.
    fn checked(keys: &Value) -> Result<Option<Way>, String> {
        let secret = format!("{}=", "A".repeat(43));
        let config = Configuration::parse(&keys.to_string(), |name| {
            (name == crate::config::SECRET_KEY_ENV).then(|| secret.clone())
        })
        .map_err(|e| e.to_string())?;
        config.clone().check().map_err(|e| e.to_string())?;
        config.mail.way(&config.smtp).map_err(|e| e.to_string())
    }

    #[test]
    fn enabled_mail_requires_secret_key() {
        Configuration::parse("{}", |_| None)
            .expect("parse")
            .check()
            .expect("disabled mail needs no FVOCI_SECRET_KEY");
        for keys in [
            json!({"smtp_host": "smtp.example.test", "mail_from": "sender@example.test"}),
            cloudflare(),
        ] {
            let error = Configuration::parse(&keys.to_string(), |_| None)
                .expect("parse")
                .check()
                .expect_err("enabled mail without FVOCI_SECRET_KEY must fail")
                .to_string();
            assert!(
                error.contains(crate::config::SECRET_KEY_ENV),
                "expected FVOCI_SECRET_KEY in error: {error}"
            );
        }
    }

    fn cloudflare() -> Value {
        json!({
            "mail_transport": "cloudflare",
            "cloudflare_account_id": "0123456789abcdef0123456789abcdef",
            "cloudflare_api_token": TOKEN,
            "mail_from": "sender@example.test",
        })
    }

    #[test]
    fn the_transport_is_smtp_with_a_host_and_nothing_without() {
        assert!(matches!(checked(&json!({})), Ok(None)));
        let smtp = json!({"smtp_host": "smtp.example.test", "mail_from": "sender@example.test"});
        assert!(matches!(checked(&smtp), Ok(Some(Way::Smtp))));
        let mut named = smtp;
        named["mail_transport"] = Value::from("smtp");
        assert!(matches!(checked(&named), Ok(Some(Way::Smtp))));
        let empty = json!({"mail_transport": ""});
        assert!(matches!(checked(&empty), Ok(None)), "empty is unset");
        let error = checked(&json!({"mail_transport": "smtp", "mail_from": "sender@example.test"}))
            .expect_err("no relay");
        assert!(error.contains("smtp_host"), "{error}");
        let error = checked(&json!({"mail_transport": "postmark"})).expect_err("unknown");
        assert!(
            error.contains("wrong type") || error.contains("unknown variant"),
            "{error}"
        );
        let mut env = BTreeMapEnv::default();
        env.0.push(("FVOCI_MAIL_TRANSPORT", "cloudflare"));
        let config = Configuration::parse("{}", |name| env.get(name)).expect("parse");
        assert_eq!(config.mail.mail_transport, Some(MailTransport::Cloudflare));
    }

    #[test]
    fn email_verification_is_off_by_default_and_needs_a_way_of_sending() {
        let config = Configuration::parse("{}", |_| None).expect("parse");
        assert!(!config.mail.email_verification, "off unless turned on");
        let error = checked(&json!({"email_verification": true})).expect_err("no mail");
        assert!(error.contains("email_verification"), "{error}");
        let mut smtp =
            json!({"smtp_host": "smtp.example.test", "mail_from": "sender@example.test"});
        smtp["email_verification"] = Value::Bool(true);
        assert!(matches!(checked(&smtp), Ok(Some(Way::Smtp))));
        let mut cloudflare = cloudflare();
        cloudflare["email_verification"] = Value::Bool(true);
        assert!(matches!(checked(&cloudflare), Ok(Some(Way::Cloudflare(_)))));
        let mut env = BTreeMapEnv::default();
        env.0.push(("FVOCI_EMAIL_VERIFICATION", "true"));
        let config = Configuration::parse("{}", |name| env.get(name)).expect("parse");
        assert!(config.mail.email_verification, "turned on by its variable");
        assert!(config.check().is_err(), "and refused without mail");
    }

    #[test]
    fn a_provider_without_a_key_it_needs_is_refused_by_the_keys_name() {
        assert!(matches!(
            checked(&cloudflare()),
            Ok(Some(Way::Cloudflare(_)))
        ));
        for key in ["cloudflare_account_id", "cloudflare_api_token", "mail_from"] {
            let mut keys = cloudflare();
            keys.as_object_mut().expect("an object").remove(key);
            let error = checked(&keys).expect_err("a missing key");
            assert!(error.contains(key), "{key}: {error}");
            assert!(!error.contains(TOKEN), "{error}");
        }
    }

    #[test]
    fn keys_the_chosen_way_does_not_read_are_refused() {
        for (key, value) in [("smtp_host", "smtp.example.test"), ("smtp_user", "user")] {
            let mut keys = cloudflare();
            keys[key] = Value::from(value);
            if key == "smtp_user" {
                keys["smtp_password"] = Value::from("password");
            }
            let error = checked(&keys).expect_err("a key of SMTP");
            assert!(error.contains(key), "{key}: {error}");
        }
        let smtp = json!({
            "smtp_host": "smtp.example.test",
            "mail_from": "sender@example.test",
            "cloudflare_api_token": TOKEN,
        });
        let error = checked(&smtp).expect_err("a key of Cloudflare");
        assert!(error.contains("cloudflare_api_token"), "{error}");
        assert!(!error.contains(TOKEN), "{error}");
        let off = json!({"cloudflare_account_id": "abc"});
        let error = checked(&off).expect_err("a key without mail");
        assert!(error.contains("cloudflare_account_id"), "{error}");
        let mut endpoint =
            json!({"smtp_host": "smtp.example.test", "mail_from": "sender@example.test"});
        endpoint["mail_api_endpoint"] = Value::from("http://127.0.0.1:9");
        let error = checked(&endpoint).expect_err("SMTP takes no endpoint");
        assert!(error.contains("mail_api_endpoint"), "{error}");
    }

    #[test]
    fn the_endpoint_is_https_or_plain_to_this_machine_and_names_a_host_only() {
        let endpoint = |value: &str| {
            let mut keys = cloudflare();
            keys["mail_api_endpoint"] = Value::from(value);
            match checked(&keys) {
                Ok(Some(Way::Cloudflare(keys))) => Ok(keys.endpoint),
                Ok(other) => panic!("{other:?}"),
                Err(error) => Err(error),
            }
        };
        assert_eq!(
            endpoint("https://mail.example.test:8443/"),
            Ok("https://mail.example.test:8443".to_owned())
        );
        assert_eq!(
            endpoint("http://127.0.0.1:8025"),
            Ok("http://127.0.0.1:8025".to_owned())
        );
        assert_eq!(
            endpoint("http://[::1]:8025"),
            Ok("http://[::1]:8025".to_owned())
        );
        for refused in [
            "http://mail.example.test",
            "http://localhost:8025",
            "http://mail.localhost:8025",
            "http://0.0.0.0:8025",
            "ftp://127.0.0.1",
            "https://mail.example.test/client/v4",
            "https://mail.example.test/?x=1",
            "https://user:pass@mail.example.test",
            "not a url",
        ] {
            let error = endpoint(refused).expect_err(refused);
            assert!(error.contains("mail_api_endpoint"), "{refused}: {error}");
        }
        let mut keys = cloudflare();
        keys.as_object_mut()
            .expect("an object")
            .remove("mail_api_endpoint");
        let Ok(Some(Way::Cloudflare(keys))) = checked(&keys) else {
            panic!("the provider's own address");
        };
        assert_eq!(keys.endpoint, "https://api.cloudflare.com");
    }

    #[test]
    fn values_that_become_a_path_or_a_header_have_their_shape() {
        for (key, value) in [
            ("cloudflare_account_id", "abc/../def"),
            ("cloudflare_account_id", "abc?x"),
            ("cloudflare_api_token", "token with spaces"),
            ("cloudflare_api_token", "token\r\nX-Other: 1"),
        ] {
            let mut keys = cloudflare();
            keys[key] = Value::from(value);
            let error = checked(&keys).expect_err(value);
            assert!(error.contains(key), "{key}: {error}");
            assert!(!error.contains(value), "the value is not repeated: {error}");
        }
    }

    #[test]
    fn the_token_never_appears_in_debug_or_type_errors() {
        let config = Configuration::parse(&cloudflare().to_string(), |_| None).expect("parse");
        let debug = format!("{config:?}");
        assert!(!debug.contains(TOKEN), "{debug}");
        let Ok(Some(Way::Cloudflare(keys))) = config.mail.way(&config.smtp) else {
            panic!("Cloudflare");
        };
        let debug = format!("{keys:?}");
        assert!(!debug.contains(TOKEN), "{debug}");
        assert_eq!(keys.api_token.expose(), TOKEN);
        let error = Configuration::parse(r#"{"cloudflare_api_token": 1234567890}"#, |_| None)
            .expect_err("a number is no token")
            .to_string();
        assert!(!error.contains("1234567890"), "{error}");
        assert!(error.contains("cloudflare_api_token"), "{error}");
    }

    const SES_SECRET: &str = "private/ses+secret0123456789";

    fn ses() -> Value {
        json!({
            "mail_transport": "ses",
            "ses_region": "eu-west-2",
            "ses_access_key_id": "AKIDEXAMPLE",
            "ses_secret_access_key": SES_SECRET,
            "mail_from": "sender@example.test",
        })
    }

    #[test]
    fn ses_needs_its_region_and_keys_and_names_its_host_by_the_region() {
        let Ok(Some(Way::Ses(keys))) = checked(&ses()) else {
            panic!("SES");
        };
        assert_eq!(keys.endpoint, "https://email.eu-west-2.amazonaws.com");
        assert_eq!(keys.region, "eu-west-2");
        assert_eq!(keys.secret_access_key.expose(), SES_SECRET);
        assert!(!format!("{keys:?}").contains(SES_SECRET));
        for key in ["ses_region", "ses_access_key_id", "ses_secret_access_key"] {
            let mut keys = ses();
            keys.as_object_mut().expect("an object").remove(key);
            let error = checked(&keys).expect_err("a missing key");
            assert!(error.contains(key), "{key}: {error}");
            assert!(!error.contains(SES_SECRET), "{error}");
        }
        for (key, value) in [
            ("ses_region", "eu-west-2.evil.test/"),
            ("ses_region", "EU-WEST-2"),
            ("ses_access_key_id", "AKID/x"),
            ("ses_secret_access_key", "two words"),
        ] {
            let mut keys = ses();
            keys[key] = Value::from(value);
            let error = checked(&keys).expect_err(value);
            assert!(error.contains(key), "{key}: {error}");
            assert!(!error.contains(value), "{error}");
        }
        let mut temporary = ses();
        temporary["ses_access_key_id"] = Value::from("ASIAEXAMPLE");
        let error = checked(&temporary).expect_err("a temporary key");
        assert!(error.contains("ses_access_key_id"), "{error}");
        let mut both = ses();
        both["cloudflare_api_token"] = Value::from(TOKEN);
        let error = checked(&both).expect_err("a key of Cloudflare");
        assert!(error.contains("cloudflare_api_token"), "{error}");
        let config = Configuration::parse(&ses().to_string(), |_| None).expect("parse");
        assert!(!format!("{config:?}").contains(SES_SECRET));
        let error = Configuration::parse(r#"{"ses_secret_access_key": 1234567890}"#, |_| None)
            .expect_err("a number is no secret")
            .to_string();
        assert!(!error.contains("1234567890"), "{error}");
    }

    fn oci() -> Value {
        json!({
            "mail_transport": "oci",
            "oci_region": "ap-seoul-1",
            "oci_tenancy": "ocid1.tenancy.oc1..aaaaaaaaba3pv6wkcr4jqae5f15p2b2m2yt2j6rx32uzr4h25vqstifsfdsq",
            "oci_user": "ocid1.user.oc1..aaaaaaaat5nvwcna5j6aqzjcaty5eqbb6qt2jvpkanghtgdaqedqw3rynjq",
            "oci_fingerprint": "73:61:a2:21:67:e0:df:be:7e:4b:93:1e:15:98:a5:b7",
            "oci_private_key_file": "oci_api_key.pem",
            "oci_compartment": "ocid1.compartment.oc1..aaaaaaaam3we6vgnherjq5q2idnccdflvjsnog7mlr6rtdb25gilchfeyjxa",
            "mail_from": "sender@example.test",
        })
    }

    #[test]
    fn oci_needs_its_keys_and_names_its_host_by_the_region() {
        let Ok(Some(Way::Oci(keys))) = checked(&oci()) else {
            panic!("OCI");
        };
        assert_eq!(
            keys.endpoint,
            "https://cell0.submit.email.ap-seoul-1.oci.oraclecloud.com"
        );
        assert_eq!(keys.private_key_file, PathBuf::from("oci_api_key.pem"));
        for key in [
            "oci_region",
            "oci_tenancy",
            "oci_user",
            "oci_fingerprint",
            "oci_private_key_file",
            "oci_compartment",
        ] {
            let mut keys = oci();
            keys.as_object_mut().expect("an object").remove(key);
            let error = checked(&keys).expect_err("a missing key");
            assert!(error.contains(key), "{key}: {error}");
        }
        for (key, value) in [
            ("oci_region", "ap-seoul-1.evil.test"),
            ("oci_tenancy", "ocid1.tenancy\"/x"),
            ("oci_user", "OCID1.USER"),
            ("oci_compartment", "ocid1.compartment oc1"),
            ("oci_fingerprint", "73:61:zz"),
            (
                "oci_fingerprint",
                "73:61:A2:21:67:E0:DF:BE:7E:4B:93:1E:15:98:A5:B7",
            ),
            ("oci_fingerprint", "73:61:a2"),
            ("oci_fingerprint", ":::::::::::::::"),
        ] {
            let mut keys = oci();
            keys[key] = Value::from(value);
            let error = checked(&keys).expect_err(value);
            assert!(error.contains(key), "{key}: {error}");
        }
        let mut both = oci();
        both["ses_region"] = Value::from("eu-west-2");
        let error = checked(&both).expect_err("a key of SES");
        assert!(error.contains("ses_region"), "{error}");
    }

    /// Environment variables for [`Configuration::parse`].
    #[derive(Default)]
    struct BTreeMapEnv(Vec<(&'static str, &'static str)>);

    impl BTreeMapEnv {
        fn get(&self, name: &str) -> Option<String> {
            self.0
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }
}
