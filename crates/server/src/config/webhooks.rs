//! The delivery of the organizations' webhooks (`webhook_*`): where they may post, how
//! long a post may take, how often a delivery is tried, when an endpoint that keeps
//! failing is turned off, and how long the log of deliveries is kept. And where the
//! reader of a workspace may fetch from (`reader_allow_private_addresses`), the other
//! requests the server sends to addresses the organizations' members name.

use std::time::Duration;

use anyhow::bail;
use serde::Deserialize;

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 6] = [
    ("webhook_allow_private_addresses", super::EnvKind::Flag),
    ("reader_allow_private_addresses", super::EnvKind::Flag),
    ("webhook_timeout_seconds", super::EnvKind::Number),
    ("webhook_max_attempts", super::EnvKind::Number),
    ("webhook_disable_after_failures", super::EnvKind::Number),
    ("webhook_retention_days", super::EnvKind::Number),
];

/// The most seconds a post may take.
const MOST_TIMEOUT_SECONDS: u64 = 60;
/// The most times a delivery may be tried: past some 30 the backoff waits six hours
/// between tries already.
const MOST_ATTEMPTS: u32 = 30;
/// The most days the log of deliveries may be kept.
const MOST_RETENTION_DAYS: u32 = 365;

/// The keys of the webhooks, flattened into the main `Configuration`.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct WebhookSettings {
    /// Whether an endpoint may be at an address that is not public (loopback, private
    /// networks, link-local) and over plain `http`: for an installation that posts
    /// inside its own network. Off, such an endpoint is neither registered nor posted
    /// to.
    pub webhook_allow_private_addresses: bool,
    /// Whether the reader may fetch a page or a feed at an address that is not public,
    /// and over plain `http`: for an installation whose members read what is inside its
    /// own network. Off, such an address is refused before anything is sent to it, and
    /// a plain `http` address is fetched as `https`.
    pub reader_allow_private_addresses: bool,
    /// How long one post may take, connecting and answering: 1 to 60 seconds.
    pub webhook_timeout_seconds: u64,
    /// How many times a delivery is tried before it fails for good: 1 to 30.
    pub webhook_max_attempts: u32,
    /// How many tries to an endpoint fail in a row before the server turns it off and
    /// tells the organization's administrators: at least 1.
    pub webhook_disable_after_failures: u32,
    /// How many days a settled delivery stays in the log: 1 to 365.
    pub webhook_retention_days: u32,
    /// Whether the deliveries are posted only when called (`app::tend_webhooks`), and
    /// no task does it every few seconds. Not a configuration file key: the tests set
    /// it, as they set `notifications_by_hand`.
    #[serde(skip)]
    pub webhooks_by_hand: bool,
}

impl Default for WebhookSettings {
    fn default() -> Self {
        Self {
            webhook_allow_private_addresses: false,
            reader_allow_private_addresses: false,
            webhook_timeout_seconds: 10,
            webhook_max_attempts: 12,
            webhook_disable_after_failures: 50,
            webhook_retention_days: 14,
            webhooks_by_hand: false,
        }
    }
}

impl WebhookSettings {
    /// Checks that every number is in its range.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first key out of its range.
    pub(super) fn check(&self) -> anyhow::Result<()> {
        if !(1..=MOST_TIMEOUT_SECONDS).contains(&self.webhook_timeout_seconds) {
            bail!(
                "webhook_timeout_seconds must be 1 to {MOST_TIMEOUT_SECONDS}, not {}",
                self.webhook_timeout_seconds
            );
        }
        if !(1..=MOST_ATTEMPTS).contains(&self.webhook_max_attempts) {
            bail!(
                "webhook_max_attempts must be 1 to {MOST_ATTEMPTS}, not {}",
                self.webhook_max_attempts
            );
        }
        if self.webhook_disable_after_failures == 0 {
            bail!("webhook_disable_after_failures must be at least 1");
        }
        if !(1..=MOST_RETENTION_DAYS).contains(&self.webhook_retention_days) {
            bail!(
                "webhook_retention_days must be 1 to {MOST_RETENTION_DAYS}, not {}",
                self.webhook_retention_days
            );
        }
        Ok(())
    }

    /// How long one post may take.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        Duration::from_secs(self.webhook_timeout_seconds)
    }

    /// How long a settled delivery stays in the log.
    #[must_use]
    pub fn retention(&self) -> Duration {
        Duration::from_hours(u64::from(self.webhook_retention_days) * 24)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_pass_their_check_and_each_bound_is_refused_past_it() {
        WebhookSettings::default().check().expect("the defaults");
        for (settings, key) in [
            (
                WebhookSettings {
                    webhook_timeout_seconds: 0,
                    ..WebhookSettings::default()
                },
                "webhook_timeout_seconds",
            ),
            (
                WebhookSettings {
                    webhook_timeout_seconds: 61,
                    ..WebhookSettings::default()
                },
                "webhook_timeout_seconds",
            ),
            (
                WebhookSettings {
                    webhook_max_attempts: 31,
                    ..WebhookSettings::default()
                },
                "webhook_max_attempts",
            ),
            (
                WebhookSettings {
                    webhook_disable_after_failures: 0,
                    ..WebhookSettings::default()
                },
                "webhook_disable_after_failures",
            ),
            (
                WebhookSettings {
                    webhook_retention_days: 0,
                    ..WebhookSettings::default()
                },
                "webhook_retention_days",
            ),
        ] {
            let error = settings.check().expect_err(key).to_string();
            assert!(error.contains(key), "{error}");
        }
    }
}
