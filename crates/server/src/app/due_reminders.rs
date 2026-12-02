//! Automated `D-1` (day before) and `D-0` (due day) deadline reminders.
//!
//! Runs as an independent periodic sweep (`start_upkeep`) so due-date reminders arrive
//! promptly in each assignee's IANA time zone without coupling to hourly session cleanup.
//! Deduplication is persisted in `due_reminder_sent(org_id, user_id, block_id, due_date, kind)` so
//! server restarts never re-send a reminder.
//!
//! Privacy boundaries:
//! - Diaries (`ContainerKind::Diary`) and deleted, trashed, template, or revoked containers
//!   produce zero in-app notifications and zero emails.
//! - Personal spaces (`OrgKind::Personal`) may receive in-app notifications (visible only
//!   inside password-authenticated sessions), and NEVER send external reminder emails.

use std::time::Duration;

use fvoci_model::{
    ContainerKinds, DueReminderKind, DueReminderTarget, OrgKind, TimeZone, add_days,
    classify_due_reminder, day_at,
};
use fvoci_store::DueSoonCardCandidate;

use super::App;
use super::language::Language;
use super::mail::{Content, DueReminderMail, Letter};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// Interval between scheduled due-reminder sweeps (15 minutes).
const DUE_REMINDER_INTERVAL: Duration = Duration::from_mins(15);

/// Maximum candidates inspected per paginated query round.
const DUE_REMINDER_ROUND: i64 = 200;

/// Maximum pagination rounds per sweep invocation.
const DUE_REMINDER_MAX_ROUNDS: usize = 10;

/// Maximum notifications retained per user (matches `notifications.rs`).
const MOST_NOTIFICATIONS_PER_USER: i64 = 10_000;

/// Reminder sources currently active in the periodic sweep.
///
/// Future Trip lodging free-cancellation sweeps plug in by adding
/// [`DueReminderTarget::TripLodgingCancellation`] here and sharing
/// [`classify_due_reminder`] and `Store::claim_due_reminder`.
const ACTIVE_TARGETS: &[DueReminderTarget] = &[DueReminderTarget::Card];

/// Starts the periodic due-reminder sweep task; returns `None` when
/// `notifications_by_hand` is enabled (tests drive sweeps directly).
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    if app.config().notifications_by_hand {
        return None;
    }
    let app = app.clone();
    Some(RecurringTask::spawn_starting_now(
        "dueReminders",
        DUE_REMINDER_INTERVAL,
        move || {
            let app = app.clone();
            async move { app.notify_due_reminders_upkeep().await }
        },
    ))
}

impl App {
    /// Runs one full sweep across all active [`DueReminderTarget`] sources at `now`,
    /// returning the total number of notifications created.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or a database query fails.
    pub async fn notify_due_reminders(&self, now: i64) -> Result<u64, AppError> {
        let mut total = 0_u64;
        for target in ACTIVE_TARGETS {
            total += match target {
                DueReminderTarget::Card => self.notify_due_soon_cards(now).await?,
                DueReminderTarget::TripLodgingCancellation => 0,
            };
        }
        Ok(total)
    }

    /// Creates `due_soon` (`D-1`) and `due_today` (`D-0`) notifications for incomplete
    /// assigned board cards whose local calendar due date is tomorrow or today in each
    /// assignee's IANA time zone, deduplicated via `due_reminder_sent`.
    ///
    /// When outgoing mail is configured, shared-organization reminders also queue one
    /// non-blocking background reminder email. Personal spaces (`OrgKind::Personal`) never
    /// emit external emails.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or a database query fails.
    pub async fn notify_due_soon_cards(&self, now: i64) -> Result<u64, AppError> {
        #[expect(clippy::disallowed_methods, reason = "scheduled due reminders")]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let utc_day = day_at(now, &TimeZone::default())
            .ok_or_else(|| AppError::internal("current timestamp is outside supported years"))?;
        // A +/- 2 day UTC bounding window covers every valid IANA time zone (UTC-12 to
        // UTC+14) for both calendar-date and timestamped due values.
        let min_due_date = add_days(&utc_day, -2).unwrap_or_else(|| utc_day.clone());
        let max_due_date = add_days(&utc_day, 2).unwrap_or(utc_day);

        let mut cursor: Option<(String, String, String)> = None;
        let mut sent = 0_u64;

        for _ in 0..DUE_REMINDER_MAX_ROUNDS {
            let after = cursor
                .as_ref()
                .map(|(due_date, card, user)| (due_date.as_str(), card.as_str(), user.as_str()));
            let batch = app
                .store()
                .due_soon_card_candidates(
                    Some(&min_due_date),
                    &max_due_date,
                    after,
                    DUE_REMINDER_ROUND,
                )
                .await?;
            let Some(last) = batch.last() else {
                break;
            };
            cursor = Some((
                last.due_date.clone(),
                last.card_id.clone(),
                last.user_id.clone(),
            ));
            let reached_limit =
                i64::try_from(batch.len()).unwrap_or(i64::MAX) >= DUE_REMINDER_ROUND;
            for candidate in &batch {
                if app.notify_due_soon_card(candidate, now).await? {
                    sent += 1;
                }
            }
            if !reached_limit {
                break;
            }
        }
        Ok(sent)
    }

    /// Housekeeping entry point for [`App::notify_due_reminders`]: logs errors and leaves
    /// remaining work for the next scheduled run.
    pub async fn notify_due_reminders_upkeep(&self) {
        if self.config().notifications_by_hand || !self.holds_server_lock() {
            return;
        }
        match self.notify_due_reminders(now_millis()).await {
            Ok(0) => {}
            Ok(sent) => tracing::info!(sent, "sent due-date reminder notifications"),
            Err(error) => tracing::error!(%error, "unable to send due-date reminder notifications"),
        }
    }

    /// Evaluates one candidate card assignment in the assignee's IANA time zone, verifies
    /// board readability, atomically claims the ledger slot and inserts the in-app
    /// notification, broadcasts via WebSocket, and queues an optional reminder email for
    /// shared organizations.
    async fn notify_due_soon_card(
        &self,
        candidate: &DueSoonCardCandidate,
        now: i64,
    ) -> Result<bool, AppError> {
        let tz: TimeZone = candidate.user_time_zone.parse().unwrap_or_default();
        let today = day_at(now, &tz)
            .or_else(|| day_at(now, &TimeZone::default()))
            .ok_or_else(|| AppError::internal("current timestamp is outside supported years"))?;
        let local_due_date = match candidate.due_millis {
            Some(ms) => day_at(ms, &tz)
                .or_else(|| day_at(ms, &TimeZone::default()))
                .unwrap_or_else(|| candidate.due_date.clone()),
            None => candidate.due_date.clone(),
        };
        let Some(reminder_kind) = classify_due_reminder(&today, &local_due_date) else {
            return Ok(false);
        };
        let org_app = self.in_organization(&candidate.org_id)?;
        let readable = org_app
            .in_workspace(&candidate.workspace_id)
            .reaching(ContainerKinds::BOARDS)
            .container_access(&candidate.user_id, &candidate.board_id)
            .await?
            .is_some_and(|access| access.grant.reads_on_joining() && !access.container.is_template);
        if !readable
            || !self
                .store()
                .notify_due_soon_card(
                    candidate,
                    &local_due_date,
                    reminder_kind,
                    now,
                    MOST_NOTIFICATIONS_PER_USER,
                )
                .await?
        {
            return Ok(false);
        }
        self.ws()
            .notifications_changed(&candidate.user_id, &[&candidate.org_id])
            .await;
        org_app.maybe_queue_due_reminder_mail(candidate, &local_due_date, reminder_kind);
        Ok(true)
    }

    /// Queues one background due-reminder email when outgoing mail is enabled and the
    /// card belongs to a shared organization. Personal spaces never emit external mail.
    fn maybe_queue_due_reminder_mail(
        &self,
        candidate: &DueSoonCardCandidate,
        local_due_date: &str,
        reminder_kind: DueReminderKind,
    ) {
        if candidate.org_kind != OrgKind::Shared
            || candidate.user_email.is_empty()
            || !self.inner.mail.is_enabled()
        {
            return;
        }
        let Some(queued) = self.inner.mail.queue_due_reminder(&candidate.user_id) else {
            return;
        };
        let link = self.settings().server_url().at(&format!(
            "/w/{}/boards/{}/-/{}",
            candidate.workspace_id, candidate.board_id, candidate.card_id
        ));
        let language = Language::written_in(&candidate.user_language).unwrap_or(Language::English);
        let app = self.clone();
        let candidate = candidate.clone();
        let due_date = local_due_date.to_owned();
        self.spawn_background(async move {
            let outcome = queued
                .deliver(
                    &app.inner.mail,
                    || {
                        let letter = Letter {
                            to: candidate.user_email.clone(),
                            content: Content::due_reminder(
                                &link,
                                language,
                                &DueReminderMail {
                                    card_title: &candidate.card_title,
                                    board_title: &candidate.board_title,
                                    due_date: &due_date,
                                    kind: reminder_kind,
                                },
                            ),
                        };
                        async move { Ok::<Letter, AppError>(letter) }
                    },
                    || {
                        let app = app.clone();
                        let candidate = candidate.clone();
                        async move {
                            Ok(app
                                .store()
                                .is_due_reminder_card_still_eligible(&candidate)
                                .await?)
                        }
                    },
                )
                .await;
            if let Err(error) = outcome {
                tracing::warn!(%error, "unable to deliver due-date reminder email");
            }
        });
    }
}
