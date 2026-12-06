//! Verified email-domain mapping for organization OIDC SSO discovery.
//!
//! An organization claims an email domain (such as `acme.example`) and proves ownership
//! via a DNS TXT record (`_fvoci-sso.<domain>`) holding its verification token.
//! At most one organization may hold a verified claim on a domain at a time.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::{RefusalReason, Refusals};

/// Maximum number of claimed domains an organization may hold at once.
pub const ORG_VERIFIED_DOMAINS_MAX: usize = 20;

/// Maximum length of a domain name in ASCII bytes (RFC 1035).
pub const ORG_DOMAIN_MAX_BYTES: usize = 253;

/// DNS label prepended to a claimed domain for TXT verification (`_fvoci-sso.<domain>`).
pub const DNS_TXT_RECORD_PREFIX: &str = "_fvoci-sso.";

/// Prefix of every DNS TXT verification token (`fvoci-sso-verify=<random>`).
pub const DNS_TXT_TOKEN_PREFIX: &str = "fvoci-sso-verify=";

/// A parsed, normalized, lowercase UTS #46 ASCII (Punycode) multi-label email domain.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct EmailDomain(String);

impl EmailDomain {
    /// Parses and normalizes `raw` via UTS #46 IDNA ASCII conversion and RFC 1035
    /// multi-label hostname rules, or returns a refusal naming `/domain`.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming `/domain` if `raw` is blank, exceeds
    /// [`ORG_DOMAIN_MAX_BYTES`] ASCII bytes, is an IP literal, or is not a valid
    /// multi-label hostname.
    pub fn parse(raw: &str) -> Result<Self, Refusals> {
        let trimmed = raw.trim();
        let mut refused = Refusals::new();
        if trimmed.is_empty() {
            refused.refuse("domain", RefusalReason::Required, "domain is required");
            return Err(refused);
        }
        // Reject grossly oversized inputs before running IDNA mapping.
        if trimmed.len() > ORG_DOMAIN_MAX_BYTES * 4 {
            refused.refuse(
                "domain",
                RefusalReason::TooLong,
                format!("domain must be at most {ORG_DOMAIN_MAX_BYTES} bytes"),
            );
            return Err(refused);
        }
        let Ok(ascii_raw) = idna::domain_to_ascii(trimmed) else {
            refused.refuse(
                "domain",
                RefusalReason::InvalidFormat,
                "domain must be a valid hostname with at least two labels (for example acme.example)",
            );
            return Err(refused);
        };
        let without_dot = ascii_raw.strip_suffix('.').unwrap_or(&ascii_raw);
        if without_dot.len() > ORG_DOMAIN_MAX_BYTES {
            refused.refuse(
                "domain",
                RefusalReason::TooLong,
                format!("domain must be at most {ORG_DOMAIN_MAX_BYTES} bytes"),
            );
            return Err(refused);
        }
        validate_ascii_domain(without_dot).map(Self).ok_or_else(|| {
            refused.refuse(
                "domain",
                RefusalReason::InvalidFormat,
                "domain must be a valid hostname with at least two labels (for example acme.example)",
            );
            refused
        })
    }

    /// Returns the normalized lowercase ASCII domain name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the DNS TXT verification record hostname (`_fvoci-sso.<domain>`).
    #[must_use]
    pub fn txt_record_name(&self) -> String {
        txt_record_name(self)
    }
}

impl AsRef<str> for EmailDomain {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EmailDomain {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for EmailDomain {
    type Err = Refusals;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl TryFrom<&str> for EmailDomain {
    type Error = Refusals;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl TryFrom<String> for EmailDomain {
    type Error = Refusals;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl<'de> Deserialize<'de> for EmailDomain {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// How an administrator proves control over a claimed email domain.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DomainVerificationMethod {
    /// Checks DNS TXT records at `_fvoci-sso.<domain>` (or `<domain>`) for the token.
    #[default]
    DnsTxt,
}

/// A word that is no [`DomainVerificationMethod`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown domain verification method {0:?}")]
pub struct ParseDomainVerificationMethodError(pub String);

words!(
    DomainVerificationMethod,
    ParseDomainVerificationMethodError,
    DnsTxt => "dns_txt",
);

/// An email domain claimed by an organization for OIDC SSO routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgVerifiedDomain {
    /// The domain claim's identifier.
    pub id: String,
    /// Normalized lowercase ASCII domain name (`acme.example`).
    #[schema(value_type = String)]
    pub domain: EmailDomain,
    /// Verification token to publish in DNS TXT (`fvoci-sso-verify=…`).
    pub verification_token: String,
    /// Full DNS TXT hostname where the token may be published (`_fvoci-sso.acme.example`).
    pub txt_record_name: String,
    /// When ownership was verified, in milliseconds since the Unix epoch; `null` while pending.
    pub verified_at: Option<i64>,
    /// When the domain claim was added, in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// Request body to claim an email domain for an organization's OIDC SSO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewOrgVerifiedDomain {
    /// Email domain to claim (such as `acme.example`).
    #[schema(max_length = 253)]
    pub domain: String,
}

impl NewOrgVerifiedDomain {
    /// Parses and returns the normalized [`EmailDomain`], or a refusal naming `/domain`.
    ///
    /// # Errors
    ///
    /// Returns a refusal if `domain` is blank, too long, an IP literal, or not a valid
    /// multi-label hostname.
    pub fn parse_domain(&self) -> Result<EmailDomain, Refusals> {
        EmailDomain::parse(&self.domain)
    }
}

/// Request body to verify a claimed email domain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct VerifyOrgDomainRequest {
    /// Verification proof method (`dns_txt`).
    pub method: DomainVerificationMethod,
}

/// Validates an already IDNA-mapped ASCII hostname (without trailing dot) against RFC 1035
/// multi-label hostname rules.
fn validate_ascii_domain(without_dot: &str) -> Option<String> {
    if without_dot.len() < 3 || without_dot.len() > ORG_DOMAIN_MAX_BYTES {
        return None;
    }
    if without_dot.parse::<IpAddr>().is_ok() {
        return None;
    }
    let lower = without_dot.to_ascii_lowercase();
    let labels: Vec<&str> = lower.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        let bytes = label.as_bytes();
        if bytes.first() == Some(&b'-') || bytes.last() == Some(&b'-') {
            return None;
        }
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
        {
            return None;
        }
    }
    // Reject all-numeric TLDs (e.g. dotted decimal IPv4 lookalikes like `1.2.3.4`).
    let tld = labels.last()?;
    if tld.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(lower)
}

/// Extracts and parses the [`EmailDomain`] part of an email address (`local@domain`).
#[must_use]
pub fn email_domain(email: &str) -> Option<EmailDomain> {
    let trimmed = email.trim();
    let (local, host) = trimmed.split_once('@')?;
    if local.is_empty() || host.contains('@') {
        return None;
    }
    EmailDomain::parse(host).ok()
}

/// The DNS TXT record hostname where a verification token for `domain` is published.
#[must_use]
pub fn txt_record_name(domain: &EmailDomain) -> String {
    format!("{DNS_TXT_RECORD_PREFIX}{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ascii_and_idna_domains_and_rejects_malformed_or_ip_inputs() {
        for (input, want) in [
            ("Acme.Example", Some("acme.example")),
            ("  sub.corp-1.co.kr. ", Some("sub.corp-1.co.kr")),
            ("bücher.example", Some("xn--bcher-kva.example")),
            ("Bücher.Example.", Some("xn--bcher-kva.example")),
            ("xn--bcher-kva.example", Some("xn--bcher-kva.example")),
            ("localhost", None),
            ("127.0.0.1", None),
            ("::1", None),
            ("1.2.3.4", None),
            ("-bad.example", None),
            ("bad-.example", None),
            ("a..b.com", None),
            ("acme.example..", None),
            ("bad_host.example", None),
            ("user@acme.example", None),
            ("https://acme.example", None),
            ("a.b\0.com", None),
            ("", None),
        ] {
            let parsed = EmailDomain::parse(input);
            assert_eq!(
                parsed.as_ref().ok().map(EmailDomain::as_str),
                want,
                "{input:?}"
            );
        }
    }

    #[test]
    fn email_domain_traits_and_serde_enforce_invariant() {
        let parsed: EmailDomain = "Bücher.Example".parse().expect("FromStr");
        assert_eq!(parsed.as_str(), "xn--bcher-kva.example");
        assert_eq!(parsed.to_string(), "xn--bcher-kva.example");
        assert_eq!(parsed.as_ref(), "xn--bcher-kva.example");
        assert_eq!(parsed.txt_record_name(), "_fvoci-sso.xn--bcher-kva.example");
        assert_eq!(
            EmailDomain::try_from("bücher.example").expect("TryFrom"),
            parsed
        );
        let serialized = serde_json::to_string(&parsed).expect("serialize");
        assert_eq!(serialized, "\"xn--bcher-kva.example\"");
        let round_trip: EmailDomain = serde_json::from_str(&serialized).expect("deserialize");
        assert_eq!(round_trip, parsed);
        assert!(
            serde_json::from_str::<EmailDomain>("\"not a domain\"").is_err(),
            "serde rejects invalid domains"
        );
        let too_long = format!("{}.example", "a".repeat(250));
        let err = EmailDomain::parse(&too_long).expect_err("too long");
        assert_eq!(
            err.iter().next().map(|r| r.reason),
            Some(RefusalReason::TooLong),
            "oversized domain reports TooLong"
        );
    }

    #[test]
    fn extracts_domain_from_email_addresses() {
        assert_eq!(
            email_domain("Alice@ACME.Example")
                .as_ref()
                .map(EmailDomain::as_str),
            Some("acme.example")
        );
        assert_eq!(
            email_domain("alice@bücher.example")
                .as_ref()
                .map(EmailDomain::as_str),
            Some("xn--bcher-kva.example")
        );
        assert_eq!(email_domain("no-at-sign"), None);
        assert_eq!(email_domain("@acme.example"), None);
        assert_eq!(email_domain("a@b@acme.example"), None);
    }

    #[test]
    fn verification_method_accepts_only_dns_txt() {
        assert_eq!(
            DomainVerificationMethod::ALL,
            [DomainVerificationMethod::DnsTxt]
        );
        assert_eq!(
            "dns_txt".parse::<DomainVerificationMethod>(),
            Ok(DomainVerificationMethod::DnsTxt)
        );
        assert!(
            "admin_email".parse::<DomainVerificationMethod>().is_err(),
            "legacy admin_email method is rejected"
        );
        assert_eq!(
            serde_json::from_str::<VerifyOrgDomainRequest>("{}").expect("default"),
            VerifyOrgDomainRequest {
                method: DomainVerificationMethod::DnsTxt,
            }
        );
        assert!(
            serde_json::from_str::<VerifyOrgDomainRequest>(r#"{"method":"admin_email"}"#).is_err(),
            "serde rejects admin_email"
        );
    }
}
