//! Verified email-domain mapping for organization OIDC SSO discovery.
//!
//! An organization claims an email domain (such as `acme.example`) and proves ownership
//! either via a DNS TXT record (`_fvoci-sso.<domain>`) holding its verification token or
//! via a server-verified email address of an administrator on that non-consumer domain.
//! At most one organization may hold a verified claim on a domain at a time.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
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

/// Well-known shared consumer email providers that cannot be claimed via admin-email
/// domain matching, so no user with a consumer account can hijack a shared provider.
const SHARED_EMAIL_PROVIDERS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "yahoo.co.kr",
    "yahoo.co.jp",
    "icloud.com",
    "me.com",
    "mac.com",
    "naver.com",
    "daum.net",
    "hanmail.net",
    "kakao.com",
    "nate.com",
    "proton.me",
    "protonmail.com",
    "aol.com",
    "zoho.com",
    "yandex.com",
    "qq.com",
    "163.com",
    "126.com",
];

/// How an administrator proves control over a claimed email domain.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DomainVerificationMethod {
    /// Checks DNS TXT records at `_fvoci-sso.<domain>` (or `<domain>`) for the token.
    #[default]
    DnsTxt,
    /// Checks that the requesting administrator has a server-verified email address on
    /// this non-consumer domain.
    AdminEmail,
}

/// A word that is no [`DomainVerificationMethod`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown domain verification method {0:?}")]
pub struct ParseDomainVerificationMethodError(pub String);

words!(
    DomainVerificationMethod,
    ParseDomainVerificationMethodError,
    DnsTxt => "dns_txt",
    AdminEmail => "admin_email",
);

/// An email domain claimed by an organization for OIDC SSO routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgVerifiedDomain {
    /// The domain claim's identifier.
    pub id: String,
    /// Normalized lowercase ASCII domain name (`acme.example`).
    pub domain: String,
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
    /// Parses and returns the normalized lowercase domain, or a refusal naming `/domain`.
    ///
    /// # Errors
    ///
    /// Returns a refusal if `domain` is blank, too long, an IP literal, or not a valid
    /// multi-label ASCII domain name.
    pub fn parse_domain(&self) -> Result<String, Refusals> {
        let trimmed = self.domain.trim();
        let mut refused = Refusals::new();
        if trimmed.is_empty() {
            refused.refuse("domain", RefusalReason::Required, "domain is required");
            return Err(refused);
        }
        if trimmed.len() > ORG_DOMAIN_MAX_BYTES {
            refused.refuse(
                "domain",
                RefusalReason::TooLong,
                format!("domain must be at most {ORG_DOMAIN_MAX_BYTES} bytes"),
            );
            return Err(refused);
        }
        normalize_domain(trimmed).ok_or_else(|| {
            refused.refuse(
                "domain",
                RefusalReason::InvalidFormat,
                "domain must be a valid hostname with at least two labels (for example acme.example)",
            );
            refused
        })
    }
}

/// Request body to verify a claimed email domain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct VerifyOrgDomainRequest {
    /// Verification proof method (`dns_txt` by default, or `admin_email`).
    pub method: DomainVerificationMethod,
}

/// Normalizes a domain string into a lowercase RFC 1035 multi-label hostname, returning
/// `None` for IP literals, single-label names, leading/trailing hyphens, or invalid bytes.
#[must_use]
pub fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let without_dot = trimmed.strip_suffix('.').unwrap_or(trimmed);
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

/// Extracts and normalizes the domain part of an email address (`local@domain`).
#[must_use]
pub fn email_domain(email: &str) -> Option<String> {
    let trimmed = email.trim();
    let (local, host) = trimmed.split_once('@')?;
    if local.is_empty() || host.contains('@') {
        return None;
    }
    normalize_domain(host)
}

/// Whether `domain` (already normalized lowercase) is a shared consumer email provider
/// that may not be claimed via `DomainVerificationMethod::AdminEmail`.
#[must_use]
pub fn is_shared_email_provider(domain: &str) -> bool {
    SHARED_EMAIL_PROVIDERS.contains(&domain)
}

/// The DNS TXT record hostname where a verification token for `domain` is published.
#[must_use]
pub fn txt_record_name(domain: &str) -> String {
    format!("{DNS_TXT_RECORD_PREFIX}{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_domains_and_rejects_malformed_or_ip_inputs() {
        for (input, want) in [
            ("Acme.Example", Some("acme.example")),
            ("  sub.corp-1.co.kr. ", Some("sub.corp-1.co.kr")),
            ("xn--bcher-kva.example", Some("xn--bcher-kva.example")),
            ("localhost", None),
            ("127.0.0.1", None),
            ("::1", None),
            ("1.2.3.4", None),
            ("-bad.example", None),
            ("bad-.example", None),
            ("a..b.com", None),
            ("bad_host.example", None),
            ("user@acme.example", None),
            ("https://acme.example", None),
            ("a.b\0.com", None),
        ] {
            assert_eq!(normalize_domain(input).as_deref(), want, "{input:?}");
        }
    }

    #[test]
    fn extracts_domain_from_email_and_identifies_shared_providers() {
        assert_eq!(
            email_domain("Alice@ACME.Example"),
            Some("acme.example".to_owned())
        );
        assert_eq!(email_domain("no-at-sign"), None);
        assert_eq!(email_domain("@acme.example"), None);
        assert_eq!(email_domain("a@b@acme.example"), None);
        assert!(is_shared_email_provider("gmail.com"));
        assert!(is_shared_email_provider("naver.com"));
        assert!(!is_shared_email_provider("acme.example"));
    }

    #[test]
    fn verification_method_round_trips() {
        for method in DomainVerificationMethod::ALL {
            assert_eq!(
                method.as_str().parse::<DomainVerificationMethod>(),
                Ok(method)
            );
            assert_eq!(
                serde_json::to_value(method).expect("serialized"),
                serde_json::json!(method.as_str())
            );
        }
        assert_eq!(
            serde_json::from_str::<VerifyOrgDomainRequest>("{}").expect("default"),
            VerifyOrgDomainRequest {
                method: DomainVerificationMethod::DnsTxt,
            }
        );
    }
}
