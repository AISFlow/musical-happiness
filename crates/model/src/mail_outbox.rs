//! The outbox of outgoing mail as the server keeps it: what each message is, the lane
//! it waits in, and what became of it. One message goes to one recipient; the store
//! keeps it until an outcome is written and a while after.

use std::str::FromStr;

use crate::compliance::ParseComplianceValueError;

/// Gives a closed set of words kept as text its `ALL`, its `as_str` and its `FromStr`.
macro_rules! words {
    ($name:ident, $what:literal, $($variant:ident => $word:literal),+ $(,)?) => {
        impl $name {
            /// Every value, in the order the metrics list them.
            pub const ALL: [Self; [$($word),+].len()] = [$(Self::$variant),+];

            /// How the store, the logs and the metrics spell it.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }
        }

        impl FromStr for $name {
            type Err = ParseComplianceValueError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::ALL
                    .into_iter()
                    .find(|each| each.as_str() == s)
                    .ok_or_else(|| ParseComplianceValueError::new($what, s))
            }
        }
    };
}

/// What a message is: it decides how the message is written when its turn comes, its
/// lane, and the counters it is counted under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// The notice to an administrator of an organization that its forms took the
    /// month's cap of its plan: once a month.
    FormQuota,
}

/// Whether a message counts against its organization's mail of the month
/// ([`MailKind::class`]). Either way the suppression list, the pace and the limits of
/// an address hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MailClass {
    /// What the law has sent or what keeps an account safe: a reset, a confirmation or
    /// change of an address, a notice under PIPA (Articles 20 and 20-2 today; a breach
    /// under Article 34, a policy or a subprocessor under Articles 30 and 26, the
    /// confirmation of an export or a deletion under Articles 35 to 37 when they come),
    /// and the notice of the cap itself. Never counted against an organization's cap,
    /// nor held by it.
    StatutoryOrSecurity,
    /// What a workspace's work sends: invitations, due reminders, the mail of
    /// automations. Counted against the cap; past it, the message ends `over_quota`.
    WorkspaceOperational,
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

words!(
    MailLane,
    "mail lane",
    Recovery => "recovery",
    Invitations => "invitation",
    Notices => "notice",
);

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

words!(
    MailKind,
    "mail kind",
    PasswordReset => "password_reset",
    EmailVerification => "email_verification",
    EmailChange => "email_change",
    EmailChanged => "email_changed",
    EmailReverted => "email_reverted",
    Invitation => "invitation",
    DueReminder => "due_reminder",
    PrivacyNotice => "privacy_notice",
    FormQuota => "form_quota",
);

impl MailKind {
    /// The lane a message of this kind waits in.
    #[must_use]
    pub const fn lane(self) -> MailLane {
        match self {
            Self::PasswordReset
            | Self::EmailVerification
            | Self::EmailChange
            | Self::EmailChanged
            | Self::EmailReverted => MailLane::Recovery,
            Self::Invitation | Self::DueReminder | Self::FormQuota => MailLane::Invitations,
            Self::PrivacyNotice => MailLane::Notices,
        }
    }

    /// Whether a message of this kind counts against its organization's mail of the
    /// month. Every kind is named: a new one is classed where it is added.
    #[must_use]
    pub const fn class(self) -> MailClass {
        match self {
            Self::PasswordReset
            | Self::EmailVerification
            | Self::EmailChange
            | Self::EmailChanged
            | Self::EmailReverted
            | Self::PrivacyNotice
            | Self::FormQuota => MailClass::StatutoryOrSecurity,
            Self::Invitation | Self::DueReminder => MailClass::WorkspaceOperational,
        }
    }

    /// Whether the message lets somebody into their own account, or tells them of a
    /// change of it: it goes before the others, and is given up once it is late.
    #[must_use]
    pub const fn goes_first(self) -> bool {
        matches!(self.lane(), MailLane::Recovery)
    }
}

/// What finally became of a message, written once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// Its organization had sent its plan's mail of the month: it was not sent.
    OverQuota,
}

words!(
    MailOutcome,
    "mail outcome",
    Sent => "sent",
    Refused => "refused",
    Suppressed => "suppressed",
    GivenUp => "given_up",
    Withdrawn => "withdrawn",
    OverQuota => "over_quota",
);

/// Why the last attempt at a message did not send it: kept with the message, without a
/// reply of the way, an address or any part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

words!(
    MailError,
    "mail error class",
    Deferred => "deferred",
    WayClosed => "way_closed",
    Refused => "refused",
    Unreadable => "unreadable",
    Failed => "failed",
);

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

    #[test]
    fn only_a_workspaces_work_counts_against_the_cap() {
        let counted: Vec<MailKind> = MailKind::ALL
            .into_iter()
            .filter(|kind| kind.class() == MailClass::WorkspaceOperational)
            .collect();
        assert_eq!(counted, [MailKind::Invitation, MailKind::DueReminder]);
        assert_eq!(
            MailKind::PasswordReset.class(),
            MailClass::StatutoryOrSecurity
        );
        assert_eq!(
            MailKind::PrivacyNotice.class(),
            MailClass::StatutoryOrSecurity
        );
    }
}
