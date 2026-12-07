//! Academic domain parsing and EDU self-service verification wire types.
//!
//! Academic domains are parsed as DNS labels (IDNA UTS #46 to ASCII, lowercase, no
//! trailing dot) rather than matched by patterns or substrings. Allow and deny lists
//! (`edu_domains_allow`, `edu_domains_deny`) match whole trailing DNS labels, with deny
//! always taking precedence over allow and the default academic rules.

use std::fmt;
use std::str::FromStr;

use serde::Deserialize;

use crate::is_email_valid;

/// Maximum length of a DNS domain name in ASCII octets (RFC 1035).
const MAX_DOMAIN_LEN: usize = 253;

/// Maximum length of one DNS label in ASCII octets (RFC 1035).
const MAX_LABEL_LEN: usize = 63;

/// Why a string is not a valid DNS domain or suffix for academic verification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseDomainError {
    /// Empty domain, leading dot, or trailing dot (including fullwidth/ideographic dots).
    #[error("domain {0:?} must not be empty or have a leading or trailing dot")]
    EmptyOrEdgeDot(String),
    /// Whitespace, control characters, or non-ASCII compatibility characters.
    #[error("domain {0:?} contains disallowed characters")]
    DisallowedCharacters(String),
    /// Failed strict IDNA UTS #46 to-ASCII conversion or DNS label syntax rules.
    #[error("domain {0:?} is not a valid DNS domain")]
    InvalidDns(String),
}

/// A parsed, normalized ASCII DNS domain name (lowercase, no trailing dot, whole labels).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AcademicDomain {
    ascii: String,
    labels: Vec<String>,
}

impl AcademicDomain {
    /// Parses `raw` into a normalized ASCII DNS domain name.
    ///
    /// Rejects empty strings, leading or trailing dots, whitespace/control characters,
    /// non-ASCII dot look-alikes, non-ASCII compatibility characters that collapse into
    /// plain ASCII labels without punycode, and anything rejected by strict IDNA UTS #46
    /// (`domain_to_ascii_strict`) or LDH label syntax.
    ///
    /// # Errors
    ///
    /// Returns [`ParseDomainError`] describing why `raw` is not a valid domain.
    pub fn parse(raw: &str) -> Result<Self, ParseDomainError> {
        if raw.is_empty() || raw.starts_with('.') || raw.ends_with('.') {
            return Err(ParseDomainError::EmptyOrEdgeDot(raw.to_owned()));
        }
        if raw
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || is_non_ascii_dot(ch))
        {
            return Err(ParseDomainError::DisallowedCharacters(raw.to_owned()));
        }
        let raw_labels: Vec<&str> = raw.split('.').collect();
        if raw_labels.iter().any(|label| label.is_empty()) {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        }
        let ascii = idna::domain_to_ascii_strict(raw)
            .map_err(|_| ParseDomainError::InvalidDns(raw.to_owned()))?
            .to_ascii_lowercase();
        if ascii.is_empty()
            || ascii.len() > MAX_DOMAIN_LEN
            || ascii.starts_with('.')
            || ascii.ends_with('.')
        {
            return Err(ParseDomainError::EmptyOrEdgeDot(raw.to_owned()));
        }
        let labels: Vec<String> = ascii.split('.').map(str::to_owned).collect();
        if labels.len() != raw_labels.len() {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        }
        for (raw_label, ascii_label) in raw_labels.iter().zip(&labels) {
            if !is_valid_ascii_label(ascii_label) {
                return Err(ParseDomainError::InvalidDns(raw.to_owned()));
            }
            // Any legitimate non-ASCII label becomes a punycode A-label (`xn--...`);
            // non-ASCII characters that collapse into plain ASCII (e.g. fullwidth `ｅｄｕ`)
            // are compatibility confusables and are refused.
            if !raw_label.is_ascii() && !ascii_label.starts_with("xn--") {
                return Err(ParseDomainError::DisallowedCharacters(raw.to_owned()));
            }
        }
        Ok(Self { ascii, labels })
    }

    /// The normalized ASCII lowercase domain name (without trailing dot).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.ascii
    }

    /// The DNS labels from left-most subdomain to top-level label.
    #[must_use]
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Whether this domain matches `suffix` on whole DNS labels (exact domain or subdomain).
    #[must_use]
    pub fn matches_suffix(&self, suffix: &Self) -> bool {
        let Some(start) = self.labels.len().checked_sub(suffix.labels.len()) else {
            return false;
        };
        self.labels[start..] == suffix.labels[..]
    }

    /// Whether this domain satisfies the built-in academic domain rule:
    /// - top-level label is `edu` with at least one label under it, OR
    /// - top-level label is a two-letter ASCII country code, the label immediately under
    ///   it is `ac` or `edu`, and at least one label sits under that.
    #[must_use]
    pub fn matches_default_academic_rule(&self) -> bool {
        let count = self.labels.len();
        let Some(tld) = self.labels.last() else {
            return false;
        };
        if tld == "edu" {
            return count >= 2;
        }
        if tld.len() == 2 && tld.bytes().all(|byte| byte.is_ascii_lowercase()) {
            return count >= 3 && matches!(self.labels[count - 2].as_str(), "ac" | "edu");
        }
        false
    }
}

impl FromStr for AcademicDomain {
    type Err = ParseDomainError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl fmt::Display for AcademicDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.ascii)
    }
}

/// Compiled academic-domain matching rules from server configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EduDomainRules {
    allow: Vec<AcademicDomain>,
    deny: Vec<AcademicDomain>,
}

impl EduDomainRules {
    /// Parses configured `allow` and `deny` suffix lists once at startup.
    ///
    /// # Errors
    ///
    /// Returns [`ParseDomainError`] if any configured entry is not a valid DNS domain suffix.
    pub fn parse<S: AsRef<str>>(allow: &[S], deny: &[S]) -> Result<Self, ParseDomainError> {
        let allow = allow
            .iter()
            .map(|entry| AcademicDomain::parse(entry.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        let deny = deny
            .iter()
            .map(|entry| AcademicDomain::parse(entry.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { allow, deny })
    }

    /// Whether `domain` qualifies for EDU self-service under these rules.
    ///
    /// Precedence: deny list always wins, then allow list, then the built-in rule.
    #[must_use]
    pub fn qualifies(&self, domain: &AcademicDomain) -> bool {
        if self.deny.iter().any(|suffix| domain.matches_suffix(suffix)) {
            return false;
        }
        if self
            .allow
            .iter()
            .any(|suffix| domain.matches_suffix(suffix))
        {
            return true;
        }
        domain.matches_default_academic_rule()
    }
}

/// A parsed email address with its normalized ASCII academic domain and canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcademicEmail {
    canonical: String,
    base_local: String,
    domain: AcademicDomain,
}

impl AcademicEmail {
    /// Parses `raw` as an email address and parses its domain with [`AcademicDomain::parse`].
    ///
    /// Rejects empty local parts and sub-addressed local parts with an empty base before
    /// `'+'` (such as `+tag@mit.edu`).
    ///
    /// # Errors
    ///
    /// Returns `Err` if `raw` is not a valid email address or its domain is not a valid
    /// DNS domain.
    pub fn parse(raw: &str) -> Result<Self, ParseDomainError> {
        let trimmed = raw.trim();
        let Some((local, raw_domain)) = trimmed.split_once('@') else {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        };
        if local.is_empty() || raw_domain.contains('@') {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        }
        let base = local.split_once('+').map_or(local, |(prefix, _)| prefix);
        if base.is_empty() {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        }
        let domain = AcademicDomain::parse(raw_domain)?;
        let canonical = format!("{}@{}", local.to_lowercase(), domain.as_str());
        if !is_email_valid(&canonical) {
            return Err(ParseDomainError::InvalidDns(raw.to_owned()));
        }
        Ok(Self {
            canonical,
            base_local: base.to_lowercase(),
            domain,
        })
    }

    /// Canonical lowercased address (`local@ascii_domain`) used for sending mail.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.canonical
    }

    /// Anti-Sybil digest key (`base_local@ascii_domain`), folding RFC 5233 `+tag`
    /// sub-addressing so `alice+1@mit.edu` and `alice@mit.edu` produce the same digest.
    #[must_use]
    pub fn digest_key(&self) -> String {
        format!("{}@{}", self.base_local, self.domain.as_str())
    }

    /// The parsed DNS domain of this address.
    #[must_use]
    pub fn domain(&self) -> &AcademicDomain {
        &self.domain
    }
}

/// Request body for `POST /api/v1/org/{orgId}/edu-verification`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestEduVerification {
    /// The academic email address to send the one-time verification link to.
    pub email: String,
    /// Optional BCP 47 language tag for the verification email (e.g. `en`, `ko`).
    #[serde(default)]
    pub language: String,
}

/// Request body for `POST /api/v1/edu-verification/complete`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompleteEduVerification {
    /// The one-time secret token from the verification email link fragment.
    pub token: String,
}

const fn is_non_ascii_dot(ch: char) -> bool {
    matches!(ch, '\u{3002}' | '\u{FF0E}' | '\u{FF61}')
}

fn is_valid_ascii_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_LABEL_LEN
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_positive_domains_qualify() {
        let rules = EduDomainRules::default();
        for raw in [
            "snu.ac.kr",
            "mit.edu",
            "pku.edu.cn",
            "ox.ac.uk",
            "cs.snu.ac.kr",
            "MIT.EDU",
            "Snu.Ac.Kr",
        ] {
            let domain = AcademicDomain::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert!(rules.qualifies(&domain), "{raw} should qualify");
        }
    }

    #[test]
    fn required_negative_domains_are_refused() {
        let rules = EduDomainRules::default();
        let rejected_rule = [
            "x.ac.attacker.com",
            "attacker.edu.com",
            "evil-edu.com",
            "ac.kr",
            "edu",
            // Cyrillic homographs in TLD or SLD: IDNA turns them into punycode `xn--...`.
            "mit.\u{0435}du",
            "ox.\u{0430}c.uk",
            "snu.ac.\u{043A}r",
            "school.\u{0435}du.cn",
            "university.xn--du-7mb",
        ];
        for raw in rejected_rule {
            let domain = AcademicDomain::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert!(!rules.qualifies(&domain), "{raw} must not qualify");
        }
        // Trailing-dot forms (`EDU.`, `mit.EDU.`, ideographic dot) and fullwidth look-alikes
        // fail parsing outright.
        for unparseable in [
            "EDU.",
            "mit.EDU.",
            "snu.ac.kr.",
            ".mit.edu",
            "mit..edu",
            "mit.edu\u{3002}",
            "mit.\u{FF45}\u{FF44}\u{FF55}",
            "mit\u{3002}edu",
            "",
        ] {
            assert!(
                AcademicDomain::parse(unparseable).is_err(),
                "{unparseable:?} must be refused"
            );
        }
    }

    #[test]
    fn allow_and_deny_lists_match_whole_labels_and_deny_wins() {
        let rules = EduDomainRules::parse(
            &["kaist.korea.example", "eth-zurich.ch"],
            &["mit.edu", "sub.snu.ac.kr", "eth-zurich.ch"],
        )
        .expect("valid rules");

        let check = |raw: &str| {
            let domain = AcademicDomain::parse(raw).expect(raw);
            rules.qualifies(&domain)
        };
        assert!(check("kaist.korea.example"), "exact allow match");
        assert!(check("cs.kaist.korea.example"), "subdomain allow match");
        assert!(
            !check("evil-kaist.korea.example"),
            "substring is not a label"
        );
        assert!(
            !check("kaist.korea.example.evil.com"),
            "must match trailing suffix"
        );
        assert!(!check("mit.edu"), "deny overrides default rule");
        assert!(!check("mail.mit.edu"), "deny covers subdomains");
        assert!(check("snu.ac.kr"), "parent remains allowed");
        assert!(!check("sub.snu.ac.kr"), "denied subdomain");
        assert!(!check("eth-zurich.ch"), "deny beats allow");
    }

    #[test]
    fn academic_email_normalizes_case_and_rejects_bad_domains() {
        let email = AcademicEmail::parse("  Alice@MIT.EDU  ").expect("valid");
        assert_eq!(email.as_str(), "alice@mit.edu");
        assert_eq!(email.digest_key(), "alice@mit.edu");
        assert_eq!(email.domain().as_str(), "mit.edu");
        assert!(AcademicEmail::parse("alice@MIT.EDU.").is_err());
        assert!(AcademicEmail::parse("alice@mit.\u{FF45}\u{FF44}\u{FF55}").is_err());
    }

    #[test]
    fn academic_email_folds_sub_addressing_in_digest_key_and_rejects_empty_base() {
        for (raw, want_mail, want_key) in [
            ("s+1@mit.edu", "s+1@mit.edu", "s@mit.edu"),
            ("S+2@MIT.EDU", "s+2@mit.edu", "s@mit.edu"),
            ("s+3+lab@mit.edu", "s+3+lab@mit.edu", "s@mit.edu"),
            ("s@mit.edu", "s@mit.edu", "s@mit.edu"),
        ] {
            let email = AcademicEmail::parse(raw).expect(raw);
            assert_eq!(email.as_str(), want_mail, "{raw}");
            assert_eq!(email.digest_key(), want_key, "{raw}");
        }
        for rejected in ["+tag@mit.edu", "+@mit.edu", "++tag@mit.edu"] {
            assert!(
                AcademicEmail::parse(rejected).is_err(),
                "{rejected:?} must be refused"
            );
        }
    }
}
