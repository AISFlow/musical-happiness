//! EDU self-service domain policy, per-user cap, and the public intake form badge URL
//! (`edu_domains_allow`, `edu_domains_deny`, `edu_orgs_per_user`, `form_badge_url`).

use anyhow::bail;
use fvoci_model::EduDomainRules;
use serde::Deserialize;

use super::security::is_valid_https;

/// Default maximum number of active EDU organizations per verified user or academic address.
pub const DEFAULT_EDU_ORGS_PER_USER: u32 = 2;

/// Upper bound on `edu_orgs_per_user` so misconfiguration cannot disable anti-Sybil caps.
const MAX_EDU_ORGS_PER_USER: u32 = 100;

/// Default target of the plain "Powered by fvoci" link on public intake forms.
pub const DEFAULT_FORM_BADGE_URL: &str = "https://fvoci.com";

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 4] = [
    ("edu_domains_allow", super::EnvKind::List),
    ("edu_domains_deny", super::EnvKind::List),
    ("edu_orgs_per_user", super::EnvKind::Number),
    ("form_badge_url", super::EnvKind::Text),
];

/// Flattened EDU self-service and form-badge settings of [`super::Configuration`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct EduAndBadgeSettings {
    /// Additional DNS domain suffixes treated as academic for EDU self-service.
    pub edu_domains_allow: Vec<String>,
    /// DNS domain suffixes refused for EDU self-service even when matching built-in rules
    /// or `edu_domains_allow`.
    pub edu_domains_deny: Vec<String>,
    /// Maximum number of active EDU organizations a single verified user or academic email
    /// address may verify at once.
    pub edu_orgs_per_user: u32,
    /// Target URL of the plain "Powered by fvoci" link on `/forms/{token}` (must be a
    /// plain `https://` URL without userinfo, query string, or fragment).
    pub form_badge_url: String,
}

impl Default for EduAndBadgeSettings {
    fn default() -> Self {
        Self {
            edu_domains_allow: Vec::new(),
            edu_domains_deny: Vec::new(),
            edu_orgs_per_user: DEFAULT_EDU_ORGS_PER_USER,
            form_badge_url: DEFAULT_FORM_BADGE_URL.to_owned(),
        }
    }
}

/// Validated EDU self-service and form-badge settings kept on [`super::Settings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EduAndBadge {
    /// Parsed academic domain qualification rules (`edu_domains_allow` / `edu_domains_deny`).
    pub domains: EduDomainRules,
    /// Validated per-user / per-address active EDU organization cap.
    pub edu_orgs_per_user: u32,
    /// Validated plain `https://` link target for the form badge.
    pub form_badge_url: FormBadgeUrl,
}

/// A validated `https://` URL for the "Powered by fvoci" link on public intake forms:
/// no userinfo, no query string, no fragment, and no whitespace or control characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormBadgeUrl(String);

impl FormBadgeUrl {
    /// Parses `raw` as a plain `https://` link target without query string or fragment.
    ///
    /// # Errors
    ///
    /// Returns an error naming `form_badge_url` if the value is empty, not `https://`,
    /// or carries userinfo, a query string, a fragment, whitespace, or control characters.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        if raw.is_empty() {
            bail!("form_badge_url must not be empty");
        }
        if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!("form_badge_url must not contain whitespace or control characters");
        }
        if raw.contains(['?', '#']) {
            bail!("form_badge_url {raw:?} must not contain a query string or fragment");
        }
        let Some(rest) = raw.strip_prefix("https://") else {
            bail!("form_badge_url {raw:?} must be an https:// URL");
        };
        if !is_valid_https(rest) {
            bail!("form_badge_url {raw:?} is not a valid https:// URL");
        }
        Ok(Self(raw.to_owned()))
    }

    /// The validated URL as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl EduAndBadgeSettings {
    /// Validates and parses the EDU domain lists, active-org cap, and form badge URL.
    ///
    /// # Errors
    ///
    /// Returns an error naming the offending key if any suffix cannot be parsed as a DNS
    /// domain, `edu_orgs_per_user` is outside `1..=100`, or `form_badge_url` is invalid.
    pub(super) fn check(&self) -> anyhow::Result<EduAndBadge> {
        let domains = EduDomainRules::parse(&self.edu_domains_allow, &self.edu_domains_deny)
            .map_err(|error| anyhow::anyhow!("edu_domains_allow / edu_domains_deny: {error}"))?;
        if !(1..=MAX_EDU_ORGS_PER_USER).contains(&self.edu_orgs_per_user) {
            bail!(
                "edu_orgs_per_user must be 1 to {MAX_EDU_ORGS_PER_USER}, not {}",
                self.edu_orgs_per_user
            );
        }
        let form_badge_url = FormBadgeUrl::parse(&self.form_badge_url)?;
        Ok(EduAndBadge {
            domains,
            edu_orgs_per_user: self.edu_orgs_per_user,
            form_badge_url,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_check_cleanly() {
        let parsed = EduAndBadgeSettings::default()
            .check()
            .expect("defaults valid");
        assert_eq!(parsed.edu_orgs_per_user, 2);
        assert_eq!(parsed.form_badge_url.as_str(), "https://fvoci.com");
    }

    #[test]
    fn rejects_tracker_query_fragment_http_and_bad_caps() {
        for bad in [
            "",
            "http://fvoci.com",
            "https://fvoci.com?utm_source=form",
            "https://fvoci.com#badge",
            "https://user@fvoci.com",
            "https://fvoci.com/foo bar",
        ] {
            assert!(FormBadgeUrl::parse(bad).is_err(), "expected error: {bad}");
        }
        let zero = EduAndBadgeSettings {
            edu_orgs_per_user: 0,
            ..EduAndBadgeSettings::default()
        };
        assert!(zero.check().is_err());
        let bad_domain = EduAndBadgeSettings {
            edu_domains_allow: vec!["not a domain".to_owned()],
            ..EduAndBadgeSettings::default()
        };
        assert!(bad_domain.check().is_err());
    }
}
