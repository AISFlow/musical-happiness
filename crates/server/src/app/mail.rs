//! Outgoing mail. A message is queued in the store's outbox (`mail_outbox`), in the
//! transaction of what causes it where that is one, and the server that holds the lock
//! works the outbox off ([`drain`]): one pace for all, recovery first, shares of the
//! sending, and the hourly limits of who is mailed, kept here. How a message leaves is
//! the [`Outbound`]'s.

mod content;
mod counting;
mod drain;
mod intake;
mod mime;
mod outbound;
mod pace;
mod passkey;
mod privacy;
mod provider;
mod quota;
mod secret_link;
mod smtp;
mod suppression;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::Context as _;
use fvoci_model::{MailKind, MailLane, MailOutcome};
use fvoci_store::{MailPayload, Store};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::auth::sealed::SecretKey;
use crate::config::mail::{MailSettings, Way, is_loopback_url};
use crate::config::smtp::SmtpSettings;
use crate::error::AppError;
use crate::metrics::Metrics;

pub(super) use content::{Content, DueReminderMail, Invited, Place};
pub(super) use drain::{Drain, GuestLink, Written};
use outbound::{Mailbox, Outbound, Outgoing};
pub(super) use passkey::PasskeyAddedMail;
pub(super) use privacy::{AnnualNotice, PrivacyContact, Provision};
pub(super) use quota::Reservation;
pub(super) use secret_link::{SecretLink, SecretPage};
pub(crate) use suppression::AddressDigests;

/// One attempt, including connecting and every command or request, gets ten seconds.
const ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Maximum due-reminder emails queued per user per hour.
const DUE_REMINDER_MAIL_PER_USER_HOUR: u32 = 60;
/// What the key that seals the secrets of the outbox is derived for, from the server's.
const SEALING_PURPOSE: &str = "mail-outbox/v1";

/// Why invitation messages were not queued; nothing of the request was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InvitationRefusal {
    /// The workspace queued its hourly limit; the oldest of those leave after this.
    WorkspaceHourlyLimit(std::time::Duration),
    /// The organization queued its hourly limit; the oldest of those leave after this.
    OrgHourlyLimit(std::time::Duration),
}

/// Workspace and organization quota reservations held for one invitation-mail request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct InvitationQuotaReservation {
    workspace: Reservation,
    org: Reservation,
}

/// The optional way of sending, with the pace and the limits in front of it;
/// constructing it performs no network I/O.
#[derive(Clone)]
pub(super) struct Mailer {
    /// The way of sending, or `None` for no mail.
    sender: Option<Sender>,
    /// The sendings of the outbox, and what wakes its drain.
    drain: Arc<Drain>,
    /// Invitation messages per workspace and hour, up to `invitation_mail_per_hour`.
    workspace_quota: Arc<quota::HourlyQuota>,
    workspace_per_hour: u32,
    /// Invitation messages per organization and hour, up to the organization's limit.
    org_quota: Arc<quota::HourlyQuota>,
    /// Invitation messages per recipient email address and hour across all organizations,
    /// up to `invitation_mail_per_address_hour`.
    invitation_address_quota: Arc<quota::HourlyQuota>,
    invitation_address_per_hour: u32,
    /// Recovery messages per email address and hour, up to `mail_reset_per_account_hour`.
    reset_quota: Arc<quota::HourlyQuota>,
    /// Messages that confirm an address (a registration's first link, or the new one of
    /// an account), per address and hour, up to the same number.
    verification_quota: Arc<quota::HourlyQuota>,
    /// Resends of a registration's confirmation link, per address and hour, up to the
    /// same number: kept apart from `verification_quota` so the k-th resend takes the
    /// same count-and-turn decision whether or not a registration waits, and anonymous
    /// resends never block a first confirmation.
    verification_resend_quota: Arc<quota::HourlyQuota>,
    /// Askings for a link that confirms an account's change of its address, per account
    /// and hour, up to the same number: every asking counts, whether or not a link is
    /// mailed for it; a link that is counts at its address too (`verification_quota`).
    change_quota: Arc<quota::HourlyQuota>,
    /// Automated due-reminder emails per user and hour.
    due_reminder_quota: Arc<quota::HourlyQuota>,
    reset_per_hour: u32,
    pace: Arc<pace::Pace>,
    metrics: Metrics,
    /// The list of the addresses not mailed, if the server keeps one.
    suppression: Option<Arc<dyn suppression::SuppressionList>>,
    /// The key the secrets a message carries are sealed with in the outbox.
    sealing: SecretKey,
    /// Serializes yearly privacy-notice sweeps so concurrent runs cannot overshoot
    /// `NOTICES_WAITING_MOST`.
    privacy_notice_sweep: Arc<tokio::sync::Mutex<()>>,
}

impl std::fmt::Debug for Mailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailer")
            .field("enabled", &self.sender.is_some())
            .finish_non_exhaustive()
    }
}

/// A secret of a message's payload did not open, or the payload did not read: the
/// message cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unreadable;

impl Mailer {
    /// `server_url` is where the links of the mail lead; the way of sending is the one
    /// `mail` names (`mail_transport`, or SMTP when `smtp_host` is set). Whenever
    /// outbound mail is enabled, `secret` (`FVOCI_SECRET_KEY`) is required so sealed
    /// outbox payloads remain readable across restarts.
    ///
    /// # Errors
    /// Returns an error for settings that are invalid, when outbound mail is enabled
    /// without `secret`, or when the transport cannot be built.
    pub(super) fn new(
        settings: &SmtpSettings,
        mail: &MailSettings,
        server_url: &str,
        metrics: Metrics,
        secret: Option<&SecretKey>,
    ) -> anyhow::Result<Self> {
        settings.check()?;
        let way = mail.way(settings)?;
        if way.is_some() && is_loopback_root(server_url) {
            tracing::warn!(
                server_url,
                "mail is sent, but server_url is a loopback address: its links lead nowhere \
                 for their recipients"
            );
        }
        let outbound: Option<Arc<dyn Outbound>> = match way {
            None => None,
            Some(Way::Smtp) => Some(Arc::new(smtp::Smtp::new(settings, ATTEMPT_TIMEOUT)?)),
            Some(Way::Cloudflare(keys)) => Some(Arc::new(provider::cloudflare::Cloudflare::new(
                keys,
                provider::client(ATTEMPT_TIMEOUT)?,
            ))),
            Some(Way::Ses(keys)) => Some(Arc::new(provider::ses::Ses::new(
                keys,
                provider::client(ATTEMPT_TIMEOUT)?,
            )?)),
            Some(Way::Oci(keys)) => Some(Arc::new(provider::oci::Oci::new(
                keys,
                provider::client(ATTEMPT_TIMEOUT)?,
            )?)),
        };
        let sealing = match (outbound.is_some(), secret) {
            (_, Some(secret)) => secret.derived(SEALING_PURPOSE),
            (true, None) => anyhow::bail!(
                "mail is enabled, which needs {} (32 bytes, base64) to seal queued mail secrets \
                 across restarts",
                crate::config::SECRET_KEY_ENV,
            ),
            (false, None) => SecretKey::random(),
        };
        Self::with_outbound(settings, outbound, metrics, sealing)
    }

    /// The mailer of `settings` that sends through `outbound`, or sends nothing.
    fn with_outbound(
        settings: &SmtpSettings,
        outbound: Option<Arc<dyn Outbound>>,
        metrics: Metrics,
        sealing: SecretKey,
    ) -> anyhow::Result<Self> {
        let sender = match outbound {
            Some(outbound) => Some(Sender {
                outbound,
                from: settings
                    .mail_from
                    .parse()
                    .context("mail_from is no address mail is sent from")?,
            }),
            None => None,
        };
        metrics.mail_labels(
            &MailKind::ALL.map(MailKind::as_str),
            &MailOutcome::ALL.map(MailOutcome::as_str),
            &MailLane::ALL.map(MailLane::as_str),
        );
        Ok(Self {
            sender,
            drain: Arc::new(Drain::new(settings)?),
            workspace_quota: Arc::default(),
            workspace_per_hour: settings.invitation_mail_per_hour,
            org_quota: Arc::default(),
            invitation_address_quota: Arc::default(),
            invitation_address_per_hour: settings.invitation_mail_per_address_hour,
            reset_quota: Arc::default(),
            verification_quota: Arc::default(),
            verification_resend_quota: Arc::default(),
            change_quota: Arc::default(),
            due_reminder_quota: Arc::default(),
            reset_per_hour: settings.mail_reset_per_account_hour,
            pace: Arc::new(pace::Pace::new(settings.mail_per_second)),
            metrics,
            suppression: None,
            sealing,
            privacy_notice_sweep: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    /// This mailer, sending nothing to the addresses on the suppression list the store
    /// keeps under `digests`; with no digests (no `FVOCI_SECRET_KEY`), no list is read.
    #[must_use]
    pub(super) fn suppressing(mut self, digests: Option<AddressDigests>, store: &Store) -> Self {
        self.suppression = digests.map(|digests| {
            let list: Arc<dyn suppression::SuppressionList> =
                Arc::new(suppression::StoredList::new(digests, store.clone()));
            list
        });
        self
    }

    /// How many days the outbox keeps a message's recipient after its outcome
    /// (`mail_outbox_retention_days`).
    pub(super) fn kept_days(&self) -> u64 {
        self.drain.retention.as_secs() / 86_400
    }

    /// Whether outgoing mail transport is configured.
    pub(super) fn is_enabled(&self) -> bool {
        self.sender.is_some()
    }

    /// The payload of `fields`, as the outbox keeps it: a secret among them is sealed
    /// already ([`Mailer::seal`]).
    ///
    /// # Errors
    /// Returns an internal error if they do not serialize.
    pub(super) fn payload(fields: &impl Serialize) -> Result<MailPayload, AppError> {
        serde_json::to_string(fields)
            .map(MailPayload::new)
            .map_err(|error| AppError::internal(format!("a mail payload: {error}")))
    }

    /// `secret` sealed for the message `id`, for its payload.
    pub(super) fn seal(&self, secret: &str, id: &str) -> String {
        self.sealing.seal(secret, id.as_bytes())
    }

    /// The secret `sealed` for the message `id` sealed, as it was.
    ///
    /// # Errors
    /// Returns [`Unreadable`] if it does not open with this server's key.
    pub(super) fn open(&self, sealed: &str, id: &str) -> Result<String, Unreadable> {
        self.sealing
            .open(sealed, id.as_bytes())
            .map_err(|_| Unreadable)
    }

    /// The fields of the payload `payload`.
    ///
    /// # Errors
    /// Returns [`Unreadable`] if they are not the fields of `T`.
    pub(super) fn fields<T: DeserializeOwned>(payload: &MailPayload) -> Result<T, Unreadable> {
        serde_json::from_str(payload.as_str()).map_err(|error| {
            tracing::error!(%error, "a mail payload did not read");
            Unreadable
        })
    }

    /// Takes the turn of the pace a message of `kind` would have taken to leave, and
    /// sends nothing: for a message that is left out where the mail that others are
    /// sent afterwards must not tell it from one that is sent. The caller runs it as
    /// background work ([`super::App::spawn_background`]); while the way is closed no message
    /// leaves to be timed, and the turn is left to one that may.
    pub(super) fn pass(&self, kind: MailKind) -> impl Future<Output = ()> + Send + 'static {
        let pace = Arc::clone(&self.pace);
        async move { pace.pass_turn(kind).await }
    }

    /// Serializes yearly privacy-notice sweeps across scheduled upkeep and operator runs.
    pub(super) fn privacy_notice_sweep(&self) -> &tokio::sync::Mutex<()> {
        &self.privacy_notice_sweep
    }
}

/// A message the caller made, to one recipient; the sender is the mailer's.
pub(super) struct Letter {
    pub(super) to: String,
    pub(super) content: Content,
}

/// Whether `server_url` names no address its recipients reach, as the default does:
/// `localhost`, a loopback address (also one mapped into IPv6), or the unspecified one.
/// A root that is no URL is left to the configuration's own checks.
fn is_loopback_root(server_url: &str) -> bool {
    reqwest::Url::parse(server_url).is_ok_and(|url| is_loopback_url(&url))
}

/// A way of sending, and the address its messages come from (`mail_from`).
#[derive(Clone)]
struct Sender {
    outbound: Arc<dyn Outbound>,
    from: Mailbox,
}

impl Sender {
    /// The message of `letter`, from this sender; `None` if its recipient's address is
    /// none.
    fn outgoing(&self, letter: Letter) -> Option<Outgoing> {
        Some(Outgoing {
            from: self.from.clone(),
            to: letter.to.parse().ok()?,
            subject: letter.content.subject,
            plain: letter.content.plain,
            html: letter.content.html,
            language: letter.content.language,
        })
    }
}
