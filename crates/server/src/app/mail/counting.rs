//! What the mailer counts before a message is queued, each within its limit an hour, and what it
//! gives back when nothing was queued for it.

use std::convert::Infallible;

use tokio::time::Instant;

use super::{
    DUE_REMINDER_MAIL_PER_USER_HOUR, InvitationQuotaReservation, InvitationRefusal, Mailer,
    Reservation, quota,
};
use crate::auth::limiter::RetryAfter;

impl Mailer {
    /// Counts one automated due-reminder email to `user_id` in its hour. `None` once the
    /// user had their hourly reminders, or while outgoing mail is off.
    pub(in crate::app) fn count_due_reminder(&self, user_id: &str) -> Option<Reservation> {
        self.is_enabled()
            .then(|| {
                reserve(
                    &self.due_reminder_quota,
                    user_id,
                    DUE_REMINDER_MAIL_PER_USER_HOUR,
                )
            })
            .flatten()
    }

    /// Gives `user_id` back the due-reminder email counted under `reservation`: its
    /// reminder had been made already, or was not made.
    pub(in crate::app) fn give_back_due_reminder(&self, user_id: &str, reservation: Reservation) {
        self.due_reminder_quota.give_back(user_id, reservation);
    }

    /// Counts one recovery message to `email` (in any letter case) in the address's
    /// hour, before the account is looked up. False once the address had its hour.
    pub(in crate::app) fn count_reset(&self, email: &str) -> bool {
        reserve(
            &self.reset_quota,
            &email.to_lowercase(),
            self.reset_per_hour,
        )
        .is_some()
    }

    /// Counts one message that confirms the address `email` (of a registration's first
    /// link, or the new one of an account) in the address's hour: an address is sent no
    /// more than `mail_reset_per_account_hour` an hour, whoever asks. `None` once it had
    /// them.
    pub(in crate::app) fn count_verification(&self, email: &str) -> Option<Reservation> {
        reserve(
            &self.verification_quota,
            &email.to_lowercase(),
            self.reset_per_hour,
        )
    }

    /// Counts one resend of a confirmation link for `email` (in any letter case) in its
    /// own hourly bucket, consulted identically before looking up whether a registration
    /// waits. False once the address had `mail_reset_per_account_hour` resends in the
    /// hour.
    pub(in crate::app) fn count_verification_resend(&self, email: &str) -> bool {
        reserve(
            &self.verification_resend_quota,
            &email.to_lowercase(),
            self.reset_per_hour,
        )
        .is_some()
    }

    /// Gives `email` back the confirmation message counted under `reservation`: its
    /// registration or address change was not stored after all.
    pub(in crate::app) fn give_back_verification(&self, email: &str, reservation: Reservation) {
        self.verification_quota
            .give_back(&email.to_lowercase(), reservation);
    }

    /// Counts one link the account `user_id` asks for in the account's hour, whatever
    /// becomes of it: mailed, left out because the address is somebody's, or dropped
    /// for the address's own hour. So what the account is mailed afterwards tells
    /// nothing of the address it asked for. `None` once the account has had the number
    /// an hour: nothing is mailed then.
    pub(in crate::app) fn count_email_change(&self, user_id: &str) -> Option<Reservation> {
        reserve(&self.change_quota, user_id, self.reset_per_hour)
    }

    /// Gives `user_id` back the address-change link counted under `reservation`: the
    /// request failed before storing or queuing.
    pub(in crate::app) fn give_back_email_change(&self, user_id: &str, reservation: Reservation) {
        self.change_quota.give_back(user_id, reservation);
    }

    /// Counts all `messages` of one invitation request of the workspace `workspace_id`
    /// in the organization `org_id`, or none of them: the workspace's hourly limit
    /// first, then the organization's (`org_per_hour`), so that a workspace past its
    /// hour is told when to come back.
    pub(in crate::app) fn count_invitations(
        &self,
        workspace_id: &str,
        org_id: &str,
        org_per_hour: u32,
        messages: u32,
    ) -> Result<InvitationQuotaReservation, InvitationRefusal> {
        let now = Instant::now();
        let (workspace, org) = self
            .workspace_quota
            .take(workspace_id, messages, self.workspace_per_hour, now, || {
                self.org_quota
                    .take(org_id, messages, org_per_hour, now, || {
                        Ok::<(), InvitationRefusal>(())
                    })
                    .map(|(org, ())| org)
                    .map_err(|refusal| match refusal {
                        quota::Refusal::Limit(RetryAfter(wait)) => {
                            InvitationRefusal::OrgHourlyLimit(wait)
                        }
                        quota::Refusal::Unplaced(refusal) => refusal,
                    })
            })
            .map_err(|refusal| match refusal {
                quota::Refusal::Limit(RetryAfter(wait)) => {
                    InvitationRefusal::WorkspaceHourlyLimit(wait)
                }
                quota::Refusal::Unplaced(refusal) => refusal,
            })?;
        Ok(InvitationQuotaReservation { workspace, org })
    }

    /// Gives `workspace_id` and `org_id` back the invitation request quota held under
    /// `reservation`: queuing failed before committing.
    pub(in crate::app) fn give_back_invitations(
        &self,
        workspace_id: &str,
        org_id: &str,
        reservation: InvitationQuotaReservation,
    ) {
        self.workspace_quota
            .give_back(workspace_id, reservation.workspace);
        self.org_quota.give_back(org_id, reservation.org);
    }

    /// Checks each recipient email address (case-insensitively) against the server-wide
    /// `invitation_mail_per_address_hour` window, returning `Some(Reservation)` for
    /// addresses that fit and `None` for addresses already at their hourly quota.
    pub(in crate::app) fn admit_invitation_addresses(
        &self,
        recipients: &[String],
    ) -> Vec<Option<Reservation>> {
        let lower_keys: Vec<String> = recipients.iter().map(|addr| addr.to_lowercase()).collect();
        self.invitation_address_quota.take_each(
            &lower_keys,
            self.invitation_address_per_hour,
            Instant::now(),
        )
    }

    /// Gives back every per-address reservation in `admitted` for `recipients`.
    pub(in crate::app) fn give_back_invitation_addresses(
        &self,
        recipients: &[String],
        admitted: &[Option<Reservation>],
    ) {
        for (recipient, reservation) in recipients.iter().zip(admitted) {
            if let Some(reservation) = reservation {
                self.invitation_address_quota
                    .give_back(&recipient.to_lowercase(), *reservation);
            }
        }
    }
}

/// Counts one message for `key` in `quota`, within `per_hour`; `None` once it had them.
fn reserve(quota: &quota::HourlyQuota, key: &str, per_hour: u32) -> Option<Reservation> {
    quota
        .take(
            key,
            1,
            per_hour,
            Instant::now(),
            || Ok::<(), Infallible>(()),
        )
        .ok()
        .map(|(reservation, ())| reservation)
}
