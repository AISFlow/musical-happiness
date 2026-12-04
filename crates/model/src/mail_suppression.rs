//! The suppression list of outgoing mail as the operator console reads and changes it:
//! the addresses the server no longer mails because a provider said they bounced for
//! good or were complained of, bounced for a while too often, or were put there by the
//! operator. An address is never shown: a suppression names it by a keyed digest
//! (`addressRef`), and the operator looks one up by the address they already know.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::compliance::ParseComplianceValueError;

/// Why an address is on the suppression list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailSuppressionReason {
    /// A provider reported a permanent bounce: the mailbox or its domain does not exist,
    /// or refuses this server's mail for good.
    HardBounce,
    /// The recipient marked a message as spam (a feedback loop of a provider).
    Complaint,
    /// The operator put the address on the list.
    Manual,
    /// The address bounced for a while (a full mailbox, a server that was down) as many
    /// times as `mail_soft_bounce_threshold` within `mail_soft_bounce_window_days`.
    SoftBounceThreshold,
}

impl MailSuppressionReason {
    /// Every reason, in the order the metrics and the console list them.
    pub const ALL: [Self; 4] = [
        Self::HardBounce,
        Self::Complaint,
        Self::Manual,
        Self::SoftBounceThreshold,
    ];

    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HardBounce => "hard_bounce",
            Self::Complaint => "complaint",
            Self::Manual => "manual",
            Self::SoftBounceThreshold => "soft_bounce_threshold",
        }
    }
}

impl FromStr for MailSuppressionReason {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str() == s)
            .ok_or_else(|| ParseComplianceValueError::new("mail suppression reason", s))
    }
}

/// Who reported what put an address on the suppression list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailEventSource {
    /// Amazon SES, through a notification of Amazon SNS whose signature was verified.
    Ses,
    /// OCI Email Delivery, through a relay that signs the event with the shared secret.
    Oci,
    /// Cloudflare Email Service: the answer of its sending API, or a relay that signs
    /// the event with the shared secret.
    Cloudflare,
    /// Another relay that signs the event with the shared secret.
    Relay,
    /// The operator, in the console.
    Operator,
}

impl MailEventSource {
    /// Every source.
    pub const ALL: [Self; 5] = [
        Self::Ses,
        Self::Oci,
        Self::Cloudflare,
        Self::Relay,
        Self::Operator,
    ];

    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ses => "ses",
            Self::Oci => "oci",
            Self::Cloudflare => "cloudflare",
            Self::Relay => "relay",
            Self::Operator => "operator",
        }
    }
}

impl FromStr for MailEventSource {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|source| source.as_str() == s)
            .ok_or_else(|| ParseComplianceValueError::new("mail event source", s))
    }
}

/// One address on the suppression list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailSuppression {
    /// Identifier of the suppression; lifting it is asked by this.
    pub id: String,
    /// The keyed digest of the address (`hmac-sha256:<hex>`), never the address: the
    /// same address always has the same digest on this server.
    pub address_ref: String,
    /// Why the address is on the list.
    pub reason: MailSuppressionReason,
    /// Who reported what put it there.
    pub source: MailEventSource,
    /// When the first event of the address that led here happened, in milliseconds
    /// since the Unix epoch.
    pub first_seen_at: i64,
    /// When the last event of the address was received, in milliseconds since the
    /// Unix epoch.
    pub last_seen_at: i64,
    /// When the address was put on the list, in milliseconds since the Unix epoch.
    pub suppressed_at: i64,
    /// How many events of the address were received while it is on the list,
    /// including the one that put it there.
    pub event_count: i64,
}

/// One page of the suppression list, the most recently suppressed first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailSuppressionPage {
    /// Suppressions in descending `(suppressedAt, id)` order.
    pub entries: Vec<MailSuppression>,
    /// Cursor identifier to pass as `before` for the next page, if more entries remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<String>,
}

/// Request naming an address, with the operator's reason: looking it up, or putting
/// it on the list by hand. Posted, so that the address is in no URL or access log.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct MailSuppressionAddressRequest {
    /// The email address, in any letter case.
    pub address: String,
    /// Mandatory operator reason recorded in `operator_audit_log` (1-500 chars).
    pub reason: String,
}

impl fmt::Debug for MailSuppressionAddressRequest {
    /// Leaves the address out of debug logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailSuppressionAddressRequest")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// What the suppression list holds of one address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailSuppressionLookup {
    /// The keyed digest of the address looked up (`hmac-sha256:<hex>`).
    pub address_ref: String,
    /// Its suppression, if it is on the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppression: Option<MailSuppression>,
    /// The bounces for a while counted of it within the current window, which put it on
    /// the list when they reach `mail_soft_bounce_threshold`.
    pub soft_bounces: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_and_source_reads_back_from_its_spelling() {
        for reason in MailSuppressionReason::ALL {
            assert_eq!(reason.as_str().parse::<MailSuppressionReason>(), Ok(reason));
        }
        for source in MailEventSource::ALL {
            assert_eq!(source.as_str().parse::<MailEventSource>(), Ok(source));
        }
        assert!("bounce".parse::<MailSuppressionReason>().is_err());
        assert!("smtp".parse::<MailEventSource>().is_err());
    }

    #[test]
    fn the_debug_form_of_a_request_leaves_the_address_out() {
        let request = MailSuppressionAddressRequest {
            address: "person@example.test".to_owned(),
            reason: "ticket 7".to_owned(),
        };
        let shown = format!("{request:?}");
        assert!(!shown.contains("person@"), "{shown}");
        assert!(shown.contains("ticket 7"), "{shown}");
    }
}
