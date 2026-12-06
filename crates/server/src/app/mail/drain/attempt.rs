//! One attempt at a message the drain claimed: its turn of the pace, its writing, the
//! suppression list, the way, and the outcome or the backoff that follows
//! ([`super`] says which).

use std::time::Duration;

use fvoci_model::{MailError, MailKind, MailOutcome};
use fvoci_store::{Attempt, ClaimedMail, ServerFence};
use tokio_util::sync::CancellationToken;

use super::super::outbound::Outcome;
use super::super::{ATTEMPT_TIMEOUT, Mailer, pace};
use super::{
    CLOSED_WAY_WAIT, Drain, Ended, GuestLink, Held, RECOVERY_DEADLINE, WRITE_PAUSE, WRITES,
    Written, millis,
};
use crate::app::App;
use crate::auth::now_millis;
use crate::error::AppError;

impl App {
    /// Sends the claimed `mail` once its turn comes, and writes what became of it. A
    /// stop before its turn lets the message go, its attempt not counted. Given up as it
    /// is claimed, before it asks for a turn (which a wait of nothing for a turn that is
    /// free would still give it), and kept with the error of its last attempt: a message
    /// whose claim counts an attempt past `mail_attempts`, left after its last by a
    /// server that stopped or could not write how it ended, and a recovery message
    /// whose quarter of an hour is over.
    pub(super) async fn send_mail(&self, mail: ClaimedMail, held: Held, stop: CancellationToken) {
        let ended = match recovery_late(&mail, Duration::ZERO) {
            _ if mail.attempts > self.inner.mail.drain.attempts => {
                Ended::Finished(MailOutcome::GivenUp, None)
            }
            Some(left) if left.is_zero() => Ended::Finished(MailOutcome::GivenUp, None),
            late => self.attempt_in_turn(&mail, late, held.fence, &stop).await,
        };
        self.end_attempt(&mail, ended).await;
        drop(held);
    }

    /// Waits for the turn of `mail`, at most `late` for a recovery message, and attempts
    /// it then under the lock `fence` proves; or ends at `stop`, or once a recovery
    /// message's time is over.
    async fn attempt_in_turn(
        &self,
        mail: &ClaimedMail,
        late: Option<Duration>,
        fence: ServerFence,
        stop: &CancellationToken,
    ) -> Ended {
        let pace = &self.inner.mail.pace;
        let turn = async {
            if let Some(left) = late {
                tokio::time::timeout(left, pace.turn(mail.kind))
                    .await
                    .is_ok()
            } else {
                pace.turn(mail.kind).await;
                true
            }
        };
        tokio::select! {
            () = stop.cancelled() => Ended::Later {
                after: Duration::ZERO,
                error: None,
                attempt: Attempt::GivenBack,
            },
            came = turn => if came {
                self.attempt_mail(mail, &fence).await
            } else {
                Ended::Finished(
                    MailOutcome::GivenUp,
                    pace.is_closed().then_some(MailError::WayClosed),
                )
            },
        }
    }

    /// One attempt at `mail`, whose turn came: asks whether it is still the claim's
    /// under the lock `fence` proves, before anything is made for it; then writes it,
    /// asks the suppression list, and sends it.
    async fn attempt_mail(&self, mail: &ClaimedMail, fence: &ServerFence) -> Ended {
        let mailer = &self.inner.mail;
        let Some(sender) = mailer.sender.as_ref() else {
            return Ended::Finished(MailOutcome::GivenUp, None);
        };
        match self.store().still_claimed(fence, mail).await {
            Ok(true) => {}
            Ok(false) => return Ended::NotHeld,
            Err(error) => {
                tracing::warn!(%error, kind = mail.kind.as_str(), "a message's claim could not be read");
                return self.later(mail, None, MailError::Failed, Attempt::Counted);
            }
        }
        let (letter, guest) = match self.write_mail(mail).await {
            Ok(Written::Letter(letter, guest)) => (letter, guest),
            Ok(Written::Withdrawn) => return Ended::Finished(MailOutcome::Withdrawn, None),
            Ok(Written::Unreadable) => {
                return Ended::Finished(MailOutcome::GivenUp, Some(MailError::Unreadable));
            }
            Err(error) => {
                tracing::warn!(%error, kind = mail.kind.as_str(), "a message could not be written");
                return self.later(mail, None, MailError::Failed, Attempt::Counted);
            }
        };
        let ended = match sender.outgoing(letter) {
            // A recipient's address that is none: every way refuses it.
            None => Ended::Finished(MailOutcome::Refused, Some(MailError::Refused)),
            Some(message) if mailer.is_suppressed(&message).await => {
                Ended::Finished(MailOutcome::Suppressed, None)
            }
            Some(message) => {
                let outcome = tokio::time::timeout(ATTEMPT_TIMEOUT, sender.outbound.send(&message))
                    .await
                    .unwrap_or(Outcome::Later {
                        after: None,
                        code: None,
                    });
                let way = sender.outbound.name();
                mailer.observe(way, outcome);
                self.after_outcome(mail, way, outcome)
            }
        };
        if let Some(guest) = guest
            && ended != Ended::Finished(MailOutcome::Sent, None)
        {
            self.revoke_unsent_guest_link(mail, &guest).await;
        }
        ended
    }

    /// What follows the way's `outcome` of an attempt at `mail` through `way`.
    fn after_outcome(&self, mail: &ClaimedMail, way: &'static str, outcome: Outcome) -> Ended {
        let (kind, attempt) = (mail.kind.as_str(), mail.attempts);
        match outcome {
            Outcome::Sent => Ended::Finished(MailOutcome::Sent, None),
            Outcome::Refused { code } => {
                tracing::warn!(kind, way, attempt, code, "mail refused for good");
                Ended::Finished(MailOutcome::Refused, Some(MailError::Refused))
            }
            Outcome::Later { after, code } => {
                tracing::warn!(kind, way, attempt, code, "mail deferred");
                self.later(mail, after, MailError::Deferred, Attempt::Counted)
            }
            Outcome::PathDown { .. } => self.later(
                mail,
                Some(CLOSED_WAY_WAIT),
                MailError::WayClosed,
                Attempt::GivenBack,
            ),
        }
    }

    /// Another attempt at `mail` after its backoff, or `asked` if longer, for `error`;
    /// or its end, if it had its attempts (a counted `attempt`) or would be a late
    /// recovery message by then.
    fn later(
        &self,
        mail: &ClaimedMail,
        asked: Option<Duration>,
        error: MailError,
        attempt: Attempt,
    ) -> Ended {
        let drain = &self.inner.mail.drain;
        let counted = attempt == Attempt::Counted;
        let after = if counted {
            Drain::backoff(mail.attempts, asked)
        } else {
            asked.unwrap_or_default()
        };
        if (counted && mail.attempts >= drain.attempts)
            || recovery_late(mail, after).is_some_and(|left| left.is_zero())
        {
            return Ended::Finished(MailOutcome::GivenUp, Some(error));
        }
        Ended::Later {
            after,
            error: Some(error),
            attempt,
        }
    }

    /// Writes how `mail`'s attempt `ended`, up to [`WRITES`] times while the database
    /// fails, and logs and counts an outcome once it is written.
    async fn end_attempt(&self, mail: &ClaimedMail, ended: Ended) {
        let kind = mail.kind;
        if ended == Ended::NotHeld {
            tracing::info!(
                kind = kind.as_str(),
                "a message is no longer this server's to send: nothing is written of it"
            );
            return;
        }
        let mut pause = WRITE_PAUSE;
        for write in 1..=WRITES {
            let now = now_millis();
            let written = match ended {
                Ended::Finished(outcome, error) => {
                    self.store().finish_mail(mail, outcome, error, now).await
                }
                Ended::Later {
                    after,
                    error,
                    attempt,
                } => {
                    let not_before = now.saturating_add(millis(after));
                    self.store()
                        .retry_mail(mail, not_before, error, attempt)
                        .await
                }
                Ended::NotHeld => return,
            };
            match written {
                Ok(true) => {
                    if let Ended::Finished(outcome, error) = ended {
                        self.metrics().mail_outcome(kind.as_str(), outcome.as_str());
                        tracing::info!(
                            kind = kind.as_str(),
                            outcome = outcome.as_str(),
                            error = error.map(MailError::as_str),
                            attempts = mail.attempts,
                            "mail ended"
                        );
                    }
                    return;
                }
                Ok(false) => {
                    tracing::debug!(kind = kind.as_str(), "a message ended meanwhile");
                    return;
                }
                Err(error) if write < WRITES => {
                    tracing::debug!(%error, write, "writing how a message's attempt ended again");
                    tokio::time::sleep(pause).await;
                    pause = pause.saturating_mul(2);
                }
                Err(error) => tracing::error!(
                    %error,
                    kind = kind.as_str(),
                    "how a message's attempt ended was not written: it is sent again once its \
                     lease ends"
                ),
            }
        }
    }

    /// Writes the message `mail` is, as its kind is written.
    async fn write_mail(&self, mail: &ClaimedMail) -> Result<Written, AppError> {
        match mail.kind {
            MailKind::PasswordReset => self.write_password_reset(mail).await,
            MailKind::EmailVerification => self.write_verification(mail).await,
            MailKind::EmailChange => self.write_email_change(mail).await,
            MailKind::EmailChanged | MailKind::EmailReverted => self.write_email_notice(mail).await,
            MailKind::Invitation => {
                self.in_mail_organization(mail)?
                    .write_invitation(mail)
                    .await
            }
            MailKind::DueReminder => {
                self.in_mail_organization(mail)?
                    .write_due_reminder(mail)
                    .await
            }
            MailKind::PrivacyNotice => self.write_privacy_notice(mail).await,
        }
    }

    /// The application behind the wall of the organization of `mail`.
    fn in_mail_organization(&self, mail: &ClaimedMail) -> Result<Self, AppError> {
        let org = mail
            .org_id
            .as_deref()
            .ok_or_else(|| AppError::internal("a message of an organization without one"))?;
        self.in_organization(org)
    }

    /// Revokes the guest link made for `mail`, which its recipient was not sent: a
    /// failure is logged.
    async fn revoke_unsent_guest_link(&self, mail: &ClaimedMail, guest: &GuestLink) {
        match self.in_mail_organization(mail) {
            Ok(app) => {
                app.revoke_undelivered_guest_link(&guest.workspace_id, &guest.sender, &guest.id)
                    .await;
            }
            Err(error) => tracing::warn!(%error, "a link nobody received could not be revoked"),
        }
    }
}

/// For a recovery message, how much of its quarter of an hour is left `after` from now
/// (zero once none is); `None` for any other kind.
fn recovery_late(mail: &ClaimedMail, after: Duration) -> Option<Duration> {
    if !mail.kind.goes_first() {
        return None;
    }
    let deadline = mail.created_at.saturating_add(millis(RECOVERY_DEADLINE));
    let left = deadline
        .saturating_sub(now_millis())
        .saturating_sub(millis(after));
    Some(Duration::from_millis(u64::try_from(left).unwrap_or(0)))
}

impl Mailer {
    /// Whether the recipient of `message` is on the suppression list: a list that fails,
    /// or does not answer within [`super::super::suppression::LOOKUP_TIMEOUT`], says no,
    /// logged and counted: one message more to an address that bounced harms less than
    /// holding every message back while the database is away.
    pub(in crate::app::mail) async fn is_suppressed(
        &self,
        message: &super::super::Outgoing,
    ) -> bool {
        let Some(list) = &self.suppression else {
            return false;
        };
        let address = message.to.as_str();
        let cause = match tokio::time::timeout(
            super::super::suppression::LOOKUP_TIMEOUT,
            list.reason_of(address),
        )
        .await
        {
            Ok(Ok(Some(reason))) => {
                tracing::info!(
                    reason = reason.as_str(),
                    "mail not sent: its recipient is on the suppression list"
                );
                self.metrics
                    .mail_suppressed(super::super::suppression::counted_as(reason));
                return true;
            }
            Ok(Ok(None)) => return false,
            Ok(Err(error)) => {
                tracing::warn!(%error, "the suppression list could not be read: the message is sent");
                crate::metrics::ListUnread::Error
            }
            Err(elapsed) => {
                tracing::warn!(
                    %elapsed,
                    "the suppression list did not answer in time: the message is sent"
                );
                crate::metrics::ListUnread::Timeout
            }
        };
        self.metrics.mail_suppression_unread(cause);
        false
    }

    /// Tells the pace what an attempt through `way` became, and logs and counts the way
    /// closing or opening: one line each time, whatever many messages found it so.
    fn observe(&self, way: &'static str, outcome: Outcome) {
        match self.pace.observe(outcome) {
            Some(pace::PathChange::Closed) => {
                let code = match outcome {
                    Outcome::PathDown { code } => code,
                    _ => None,
                };
                tracing::error!(
                    way,
                    code,
                    "the way of sending is closed: it refuses the server's keys or \
                     permissions, or cannot be reached; invitations wait and one message \
                     is tried a minute"
                );
                self.metrics.mail_path_closed();
            }
            Some(pace::PathChange::Opened) => {
                tracing::info!(way, "the way of sending is open again");
                self.metrics.mail_path_opened();
            }
            None => {}
        }
    }
}
