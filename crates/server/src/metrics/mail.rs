//! The metrics of outgoing mail: what became of each message, by kind and outcome, how
//! many wait in the outbox and how long the oldest due has waited, by lane, and whether
//! the way of sending is closed. No label names an address, an account or a reply of
//! the mail provider.

use std::time::Duration;

use prometheus::{IntCounterVec, IntGauge, IntGaugeVec, Opts, Registry};

use super::scrape_read::ScrapeRead;
use super::{Metrics, PREFIX};

/// How long what a scrape read of the outbox stays fresh.
const OUTBOX_FRESH_FOR: Duration = Duration::from_secs(5);

/// The messages that wait in one lane of the outbox, as a scrape read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LaneWaiting {
    /// The lane, as the `lane` label names it.
    pub(crate) lane: &'static str,
    /// Messages without an outcome.
    pub(crate) waiting: i64,
    /// How long the earliest due of them has been due, in seconds; 0 if none is.
    pub(crate) oldest_due_seconds: i64,
}

/// The metrics of outgoing mail.
#[derive(Debug)]
pub(super) struct MailMetrics {
    outcomes: IntCounterVec,
    waiting: IntGaugeVec,
    oldest_due: IntGaugeVec,
    outbox_read: ScrapeRead,
    path_down: IntGauge,
    /// The suppression list's and the providers' events'.
    pub(super) events: super::mail_events::MailEventMetrics,
}

impl MailMetrics {
    /// Makes the metrics and registers them in `registry`; the series are at zero once
    /// the caller names their labels ([`Metrics::mail_labels`]).
    pub(super) fn register(registry: &Registry) -> prometheus::Result<Self> {
        let outcomes = IntCounterVec::new(
            Opts::new(
                "mail_outcomes_total",
                "What became of the messages of the outbox, by kind (password_reset, \
                 email_verification, email_change, email_changed, email_reverted, \
                 invitation, due_reminder, privacy_notice) and outcome: sent (the way took \
                 it), refused (refused for good), suppressed (its address is on the \
                 suppression list), given_up (not sent within its attempts or its time), \
                 withdrawn (what it was written of no longer stands).",
            )
            .namespace(PREFIX),
            &["kind", "outcome"],
        )?;
        registry.register(Box::new(outcomes.clone()))?;
        let path_down = IntGauge::with_opts(
            Opts::new(
                "mail_path_down",
                "1 while the way of sending is closed to this server (it refuses the \
                 server's keys, token or permissions, or cannot be reached): \
                 invitations wait and one message is tried a minute; 0 otherwise.",
            )
            .namespace(PREFIX),
        )?;
        registry.register(Box::new(path_down.clone()))?;
        let waiting = IntGaugeVec::new(
            Opts::new(
                "mail_outbox_waiting",
                "How many messages wait in the outbox without an outcome, by lane: \
                 recovery (resets, confirmations and notices of an address), invitation \
                 (invitations, due reminders), notice (the yearly privacy notices). Due, \
                 waiting for another attempt, or being sent; as the last scrape read them.",
            )
            .namespace(PREFIX),
            &["lane"],
        )?;
        registry.register(Box::new(waiting.clone()))?;
        let oldest_due = IntGaugeVec::new(
            Opts::new(
                "mail_outbox_oldest_due_seconds",
                "How long the earliest due message of a lane has been due, in seconds; 0 \
                 while none is. Growing while messages wait: the drain is behind, or the \
                 way is closed.",
            )
            .namespace(PREFIX),
            &["lane"],
        )?;
        registry.register(Box::new(oldest_due.clone()))?;
        let outbox_read = ScrapeRead::register(
            registry,
            "mail_outbox_read_failures_total",
            "How many reads of the outbox by a scrape failed or did not answer in time; \
             the gauges of the outbox stay as they were read before.",
            OUTBOX_FRESH_FOR,
        )?;
        Ok(Self {
            outcomes,
            waiting,
            oldest_due,
            outbox_read,
            path_down,
            events: super::mail_events::MailEventMetrics::register(registry)?,
        })
    }
}

impl Metrics {
    /// Puts at zero the series of every message `kinds` and `outcomes` name, and of
    /// every lane of `lanes`, so that a scrape shows them before anything happened.
    pub(crate) fn mail_labels(
        &self,
        kinds: &[&'static str],
        outcomes: &[&'static str],
        lanes: &[&'static str],
    ) {
        let Some(kept) = &self.kept else {
            return;
        };
        for kind in kinds {
            for outcome in outcomes {
                kept.mail
                    .outcomes
                    .with_label_values(&[kind, outcome])
                    .reset();
            }
        }
        for lane in lanes {
            kept.mail.waiting.with_label_values(&[lane]).set(0);
            kept.mail.oldest_due.with_label_values(&[lane]).set(0);
        }
    }

    /// Counts a message of `kind` that ended in `outcome`.
    pub(crate) fn mail_outcome(&self, kind: &'static str, outcome: &'static str) {
        self.mail_outcomes(kind, outcome, 1);
    }

    /// Counts `count` messages of `kind` that ended in `outcome`.
    pub(crate) fn mail_outcomes(&self, kind: &'static str, outcome: &'static str, count: u64) {
        if count > 0
            && let Some(kept) = &self.kept
        {
            kept.mail
                .outcomes
                .with_label_values(&[kind, outcome])
                .inc_by(count);
        }
    }

    /// Reads with `read` the messages that wait in each lane of the outbox, for a
    /// scrape: the read names every lane.
    pub(crate) async fn read_mail_outbox<E: std::fmt::Display + Send + 'static>(
        &self,
        read: impl Future<Output = Result<Vec<LaneWaiting>, E>> + Send + 'static,
    ) {
        let Some(kept) = &self.kept else {
            return;
        };
        let mail = &kept.mail;
        let (waiting, oldest_due) = (mail.waiting.clone(), mail.oldest_due.clone());
        let keep = move |lanes: Vec<LaneWaiting>| {
            for read in lanes {
                waiting.with_label_values(&[read.lane]).set(read.waiting);
                oldest_due
                    .with_label_values(&[read.lane])
                    .set(read.oldest_due_seconds);
            }
        };
        mail.outbox_read.read("mail_outbox", read, keep).await;
    }

    /// Records that the way of sending closed.
    pub(crate) fn mail_path_closed(&self) {
        if let Some(kept) = &self.kept {
            kept.mail.path_down.set(1);
        }
    }

    /// Records that the way of sending opened again.
    pub(crate) fn mail_path_opened(&self) {
        if let Some(kept) = &self.kept {
            kept.mail.path_down.set(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcomes(metrics: &Metrics, kind: &str, outcome: &str) -> u64 {
        metrics.kept.as_ref().map_or(0, |kept| {
            kept.mail.outcomes.with_label_values(&[kind, outcome]).get()
        })
    }

    #[test]
    fn a_message_is_counted_under_its_kind_and_outcome_only() {
        let metrics = Metrics::kept().expect("the metrics register");
        metrics.mail_outcome("invitation", "sent");
        metrics.mail_outcome("invitation", "sent");
        metrics.mail_outcome("email_changed", "suppressed");
        assert_eq!(outcomes(&metrics, "invitation", "sent"), 2);
        assert_eq!(outcomes(&metrics, "email_changed", "suppressed"), 1);
        assert_eq!(outcomes(&metrics, "invitation", "given_up"), 0);
        assert_eq!(outcomes(&metrics, "password_reset", "sent"), 0);
    }

    #[tokio::test]
    async fn the_lanes_are_at_zero_until_a_read_names_them() {
        let metrics = Metrics::kept().expect("the metrics register");
        metrics.mail_labels(&["invitation"], &["sent"], &["recovery", "invitation"]);
        let gauge = |lane: &str| {
            metrics.kept.as_ref().map_or((-1, -1), |kept| {
                (
                    kept.mail.waiting.with_label_values(&[lane]).get(),
                    kept.mail.oldest_due.with_label_values(&[lane]).get(),
                )
            })
        };
        assert_eq!((gauge("recovery"), gauge("invitation")), ((0, 0), (0, 0)));
        let read = vec![LaneWaiting {
            lane: "invitation",
            waiting: 12,
            oldest_due_seconds: 30,
        }];
        metrics
            .read_mail_outbox(async move { Ok::<_, std::convert::Infallible>(read) })
            .await;
        assert_eq!(gauge("invitation"), (12, 30));
        assert_eq!(gauge("recovery"), (0, 0));
    }
}
