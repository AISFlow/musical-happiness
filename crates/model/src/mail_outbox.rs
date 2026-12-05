//! The outbox of outgoing mail as the server keeps it: what each message is, the lane
//! it waits in, and what became of it. One message goes to one recipient; the store
//! keeps it until an outcome is written and a while after.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::compliance::ParseComplianceValueError;

/// What a message is: it decides how the message is written when its turn comes, its
/// lane, and the counters it is counted under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailKind {
    /// A link that sets a new password.
    PasswordReset,
    /// The link that confirms the address of a registration.
    EmailVerification,
    /// The link that confirms an account's new address, to that address.
    EmailChange,
    /// The notice of an account's new address, with the link that gives the address
    /// before back, to the address before.
    EmailChanged,
    /// The notice that a link gave an account its address before back, to the address
    /// it had until then.
    EmailReverted,
    /// An invitation into a workspace, a board or a wiki.
    Invitation,
    /// A reminder of a card due tomorrow or today, to its assignee.
    DueReminder,
    /// The yearly notice of how an account's data was used (PIPA Article 20-2).
    PrivacyNotice,
}

/// The lanes of the outbox, first first: what lets a person into their own account goes
/// before anything else, invitations and reminders next, the yearly notices last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MailLane {
    /// Resets, confirmations of an address, and the notices of a changed address.
    Recovery,
    /// Invitations and due reminders.
    Invitations,
    /// The yearly privacy notices.
    Notices,
}

impl MailLane {
    /// The number the store keeps the lane as, which orders the lanes.
    #[must_use]
    pub const fn number(self) -> i16 {
        match self {
            Self::Recovery => 0,
            Self::Invitations => 1,
            Self::Notices => 2,
        }
    }
}

impl MailKind {
    /// Every kind, in the order the metrics list them.
    pub const ALL: [Self; 8] = [
        Self::PasswordReset,
        Self::EmailVerification,
        Self::EmailChange,
        Self::EmailChanged,
        Self::EmailReverted,
        Self::Invitation,
        Self::DueReminder,
        Self::PrivacyNotice,
    ];

    /// Canonical storage, wire and label spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PasswordReset => "password_reset",
            Self::EmailVerification => "email_verification",
            Self::EmailChange => "email_change",
            Self::EmailChanged => "email_changed",
            Self::EmailReverted => "email_reverted",
            Self::Invitation => "invitation",
            Self::DueReminder => "due_reminder",
            Self::PrivacyNotice => "privacy_notice",
        }
    }

    /// The lane a message of this kind waits in.
    #[must_use]
    pub const fn lane(self) -> MailLane {
        match self {
            Self::PasswordReset
            | Self::EmailVerification
            | Self::EmailChange
            | Self::EmailChanged
            | Self::EmailReverted => MailLane::Recovery,
            Self::Invitation | Self::DueReminder => MailLane::Invitations,
            Self::PrivacyNotice => MailLane::Notices,
        }
    }

    /// Whether the message lets somebody into their own account, or tells them of a
    /// change of it: it goes before the others, and is given up once it is late.
    #[must_use]
    pub const fn goes_first(self) -> bool {
        matches!(self.lane(), MailLane::Recovery)
    }
}

impl FromStr for MailKind {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == s)
            .ok_or_else(|| ParseComplianceValueError::new("mail kind", s))
    }
}

/// What finally became of a message, written once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailOutcome {
    /// The way of sending took it.
    Sent,
    /// The way of sending refused it for good.
    Refused,
    /// Its recipient is on the suppression list: it was not sent.
    Suppressed,
    /// It was not sent in time, or not in as many attempts as a message gets.
    GivenUp,
    /// What it was written of no longer stands (its link ended, its account went, its
    /// sender may no longer send it): it was not sent.
    Withdrawn,
}

impl MailOutcome {
    /// Every outcome, in the order the metrics list them.
    pub const ALL: [Self; 5] = [
        Self::Sent,
        Self::Refused,
        Self::Suppressed,
        Self::GivenUp,
        Self::Withdrawn,
    ];

    /// Canonical storage, wire and label spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Refused => "refused",
            Self::Suppressed => "suppressed",
            Self::GivenUp => "given_up",
            Self::Withdrawn => "withdrawn",
        }
    }
}

impl FromStr for MailOutcome {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == s)
            .ok_or_else(|| ParseComplianceValueError::new("mail outcome", s))
    }
}

/// Why the last attempt at a message did not send it: kept with the message, without a
/// reply of the way, an address or any part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailError {
    /// The way asked for later, or did not answer in time.
    Deferred,
    /// The way was closed to the server: its keys, its permissions, or no connection.
    WayClosed,
    /// The way refused the message for good.
    Refused,
    /// A secret the message carries, sealed with the server's key, did not open: the
    /// key changed, or there was none and the server started again.
    Unreadable,
    /// Writing the message failed on the server's side (the database was away).
    Failed,
}

impl MailError {
    /// Every class.
    pub const ALL: [Self; 5] = [
        Self::Deferred,
        Self::WayClosed,
        Self::Refused,
        Self::Unreadable,
        Self::Failed,
    ];

    /// Canonical storage spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deferred => "deferred",
            Self::WayClosed => "way_closed",
            Self::Refused => "refused",
            Self::Unreadable => "unreadable",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for MailError {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|class| class.as_str() == s)
            .ok_or_else(|| ParseComplianceValueError::new("mail error class", s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_reads_back_as_its_value() {
        for kind in MailKind::ALL {
            assert_eq!(kind.as_str().parse::<MailKind>(), Ok(kind), "{kind:?}");
        }
        for outcome in MailOutcome::ALL {
            assert_eq!(outcome.as_str().parse(), Ok(outcome), "{outcome:?}");
        }
        for class in MailError::ALL {
            assert_eq!(class.as_str().parse(), Ok(class), "{class:?}");
        }
        assert!("mail".parse::<MailKind>().is_err());
    }

    #[test]
    fn recovery_goes_first_and_the_yearly_notices_last() {
        let mut lanes: Vec<MailLane> = MailKind::ALL.iter().map(|kind| kind.lane()).collect();
        lanes.sort_unstable();
        assert_eq!(lanes.first(), Some(&MailLane::Recovery));
        assert_eq!(lanes.last(), Some(&MailLane::Notices));
        assert!(MailKind::PasswordReset.goes_first());
        assert!(!MailKind::Invitation.goes_first());
        assert!(MailLane::Recovery.number() < MailLane::Invitations.number());
        assert!(MailLane::Invitations.number() < MailLane::Notices.number());
    }
}
