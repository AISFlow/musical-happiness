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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{
    ContainerKinds, DueReminderKind, DueReminderTarget, MailKind, MailOutcome, OrgKind, TimeZone,
    add_days, classify_due_reminder, day_at, new_id,
};
use fvoci_store::{ClaimedMail, DueSoonCardCandidate, MailPayload, NewMail};
use serde::{Deserialize, Serialize};

use super::App;
use super::language::Language;
use super::mail::{Content, DueReminderMail, Letter, Mailer, Reservation, Written};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// Interval between scheduled due-reminder sweeps (15 minutes).
const DUE_REMINDER_INTERVAL: Duration = Duration::from_mins(15);

/// Maximum candidates inspected per paginated query round.
const DUE_REMINDER_ROUND: i64 = 500;

/// Maximum pagination rounds per sweep invocation: a safety limit of 50,000 candidates
/// (every assigned card due within the four days of the window, less those reminded
/// on their due day), past which the next sweep resumes where this one stopped.
const DUE_REMINDER_MAX_ROUNDS: usize = 100;

/// How long a reminder's record is kept (`due_reminder_sent`): it is asked about only
/// while its due date is a day or two away, and a card that repeats in place adds a
/// pair each cycle.
const DUE_REMINDER_KEPT: Duration = Duration::from_hours(24 * 30);

/// Maximum notifications retained per user (matches `notifications.rs`).
const MOST_NOTIFICATIONS_PER_USER: i64 = 10_000;

/// Reminder sources currently active in the periodic sweep.
///
/// Future Trip lodging free-cancellation sweeps plug in by adding
/// [`DueReminderTarget::TripLodgingCancellation`] here and sharing
/// [`classify_due_reminder`] and `Store::claim_due_reminder`.
const ACTIVE_TARGETS: &[DueReminderTarget] = &[DueReminderTarget::Card];

/// The last candidate a sweep inspected, in the order of
/// `Store::due_soon_card_candidates`: `(due_date, card_id, user_id)`.
type CardCursor = (String, String, String);

/// What one sweep of the cards did.
struct CardSweep {
    /// The notifications it created.
    sent: u64,
    /// Where it stopped at [`DUE_REMINDER_MAX_ROUNDS`] with candidates left after: the
    /// next sweep starts after it. `None` once it saw the last.
    stopped_at: Option<CardCursor>,
}

/// Starts the periodic due-reminder sweep task; returns `None` when
/// `notifications_by_hand` is enabled (tests drive sweeps directly). A sweep that
/// stops at its safety limit leaves where it stopped to the next, so that the
/// candidates after the limit are not starved by those before it.
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    if app.config().notifications_by_hand {
        return None;
    }
    let app = app.clone();
    let resume: Arc<Mutex<Option<CardCursor>>> = Arc::default();
    Some(RecurringTask::spawn_starting_now(
        "dueReminders",
        DUE_REMINDER_INTERVAL,
        move || {
            let app = app.clone();
            let resume = Arc::clone(&resume);
            async move { app.notify_due_reminders_upkeep(&resume).await }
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
        Ok(self.sweep_due_reminders(now, None).await?.sent)
    }

    /// As [`App::notify_due_reminders`], starting the cards after `start_after`.
    async fn sweep_due_reminders(
        &self,
        now: i64,
        start_after: Option<CardCursor>,
    ) -> Result<CardSweep, AppError> {
        let mut swept = CardSweep {
            sent: 0,
            stopped_at: None,
        };
        for target in ACTIVE_TARGETS {
            match target {
                DueReminderTarget::Card => {
                    swept = self.notify_due_soon_cards(now, start_after.clone()).await?;
                }
                DueReminderTarget::TripLodgingCancellation => {}
            }
        }
        Ok(swept)
    }

    /// Creates `due_soon` (`D-1`) and `due_today` (`D-0`) notifications for incomplete
    /// assigned board cards whose local calendar due date is tomorrow or today in each
    /// assignee's IANA time zone, deduplicated via `due_reminder_sent`, from the
    /// candidates after `start_after`; first forgets the records of reminders older
    /// than [`DUE_REMINDER_KEPT`].
    ///
    /// When outgoing mail is configured, shared-organization reminders also queue one
    /// non-blocking background reminder email. Personal spaces (`OrgKind::Personal`) never
    /// emit external emails.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or a database query fails.
    async fn notify_due_soon_cards(
        &self,
        now: i64,
        start_after: Option<CardCursor>,
    ) -> Result<CardSweep, AppError> {
        #[expect(clippy::disallowed_methods, reason = "scheduled due reminders")]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let kept_since =
            now.saturating_sub(i64::try_from(DUE_REMINDER_KEPT.as_millis()).unwrap_or(i64::MAX));
        app.store()
            .forget_due_reminders_sent_before(kept_since)
            .await?;
        let utc_day = day_at(now, &TimeZone::default())
            .ok_or_else(|| AppError::internal("current timestamp is outside supported years"))?;
        // The assignee's today is from the day before to the day after the UTC day
        // (UTC-12 to UTC+14), and a card is reminded of on its due day and the day
        // before: a due date from the day before to two days after the UTC day. A due
        // time is indexed by its UTC day (`due_date`), which lands in the same window.
        let min_due_date = add_days(&utc_day, -1).unwrap_or_else(|| utc_day.clone());
        let max_due_date = add_days(&utc_day, 2).unwrap_or(utc_day);

        let mut cursor = start_after;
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
                return Ok(CardSweep {
                    sent,
                    stopped_at: None,
                });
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
                return Ok(CardSweep {
                    sent,
                    stopped_at: None,
                });
            }
        }
        Ok(CardSweep {
            sent,
            stopped_at: cursor,
        })
    }

    /// Housekeeping entry point for [`App::notify_due_reminders`]: starts after where
    /// the sweep before stopped (`resume`), keeps where this one stops there, logs
    /// errors and leaves remaining work for the next scheduled run.
    async fn notify_due_reminders_upkeep(&self, resume: &Mutex<Option<CardCursor>>) {
        if self.config().notifications_by_hand || !self.holds_server_lock() {
            return;
        }
        let start_after = resume.lock().expect("lock poisoned").take();
        match self.sweep_due_reminders(now_millis(), start_after).await {
            Ok(swept) => {
                if swept.sent > 0 {
                    tracing::info!(sent = swept.sent, "sent due-date reminder notifications");
                }
                if swept.stopped_at.is_some() {
                    tracing::warn!(
                        "due-date reminders stopped at the sweep's limit; the next sweep resumes there"
                    );
                }
                *resume.lock().expect("lock poisoned") = swept.stopped_at;
            }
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
        if !readable {
            return Ok(false);
        }
        if org_app
            .store()
            .is_due_reminder_sent(
                &candidate.org_id,
                &candidate.user_id,
                &candidate.card_id,
                &local_due_date,
                reminder_kind,
            )
            .await?
        {
            return Ok(false);
        }
        let mail = self.due_reminder_mail(candidate, &local_due_date, reminder_kind)?;
        let made = self
            .store()
            .notify_due_soon_card(
                candidate,
                &local_due_date,
                reminder_kind,
                now,
                MOST_NOTIFICATIONS_PER_USER,
                mail.as_ref().map(|(id, payload, _)| NewMail {
                    id,
                    kind: MailKind::DueReminder,
                    recipient: &candidate.user_email,
                    user_id: Some(&candidate.user_id),
                    org_id: Some(&candidate.org_id),
                    payload,
                    now,
                }),
            )
            .await;
        let mail_queued = mail.is_some();
        // A reminder made before, as every sweep of the day reads its card again, one not
        // made, or one whose message the organization's plan holds (`over_quota`), takes
        // none of the hour's mail.
        if let Some((_, _, reservation)) = mail
            && !matches!(made, Ok(Some(false)))
        {
            self.inner
                .mail
                .give_back_due_reminder(&candidate.user_id, reservation);
        }
        let Some(held) = made? else {
            return Ok(false);
        };
        if held {
            let outcome = MailOutcome::OverQuota.as_str();
            self.metrics()
                .mail_outcome(MailKind::DueReminder.as_str(), outcome);
        }
        self.ws()
            .notifications_changed(&candidate.user_id, &[&candidate.org_id])
            .await;
        if mail_queued && !held {
            self.wake_mail();
        }
        Ok(true)
    }

    /// The reminder email of `candidate`, its identifier, payload, and quota
    /// reservation, to be queued with its notification: when outgoing mail is enabled,
    /// the card belongs to a shared organization and the assignee had fewer than their
    /// hourly reminders. Personal spaces never emit external mail. It is counted in the
    /// hour here, and given back unless its notification is made now.
    fn due_reminder_mail(
        &self,
        candidate: &DueSoonCardCandidate,
        local_due_date: &str,
        reminder_kind: DueReminderKind,
    ) -> Result<Option<(String, MailPayload, Reservation)>, AppError> {
        if candidate.org_kind != OrgKind::Shared || candidate.user_email.is_empty() {
            return Ok(None);
        }
        let Some(reservation) = self.inner.mail.count_due_reminder(&candidate.user_id) else {
            return Ok(None);
        };
        let payload = match Mailer::payload(&ReminderMail {
            workspace_id: candidate.workspace_id.clone(),
            board_id: candidate.board_id.clone(),
            card_id: candidate.card_id.clone(),
            due_date: candidate.due_date.clone(),
            due_millis: candidate.due_millis,
            local_due_date: local_due_date.to_owned(),
            reminder: reminder_kind.as_str().to_owned(),
            language: candidate.user_language.clone(),
        }) {
            Ok(payload) => payload,
            Err(error) => {
                self.inner
                    .mail
                    .give_back_due_reminder(&candidate.user_id, reservation);
                return Err(error);
            }
        };
        Ok(Some((new_id(), payload, reservation)))
    }

    /// Writes the reminder `mail` as its attempt comes, with the titles of its card and
    /// board as they are now: withdrawn once the card is done, moved, no longer its
    /// recipient's, of another due point, past its reminder day in the recipient's
    /// current time zone, or no longer theirs to read, or the assignee turned reminders
    /// off or changed their address.
    pub(super) async fn write_due_reminder(&self, mail: &ClaimedMail) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<ReminderMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let (Some(org_id), Some(user_id), Ok(kind)) = (
            mail.org_id.clone(),
            mail.user_id.clone(),
            fields.reminder.parse::<DueReminderKind>(),
        ) else {
            return Ok(Written::Unreadable);
        };
        let candidate = DueSoonCardCandidate {
            org_id,
            org_kind: OrgKind::Shared,
            workspace_id: fields.workspace_id,
            board_id: fields.board_id,
            board_title: String::new(),
            card_id: fields.card_id,
            card_title: String::new(),
            user_id,
            user_email: mail.recipient.clone(),
            due_date: fields.due_date,
            due_millis: fields.due_millis,
            user_time_zone: String::new(),
            user_language: fields.language,
        };
        let Some(titles) = self.store().due_reminder_mail_titles(&candidate).await? else {
            return Ok(Written::Withdrawn);
        };
        let effective_now = if self.config().notifications_by_hand {
            mail.created_at
        } else {
            now_millis()
        };
        let tz: TimeZone = titles.user_time_zone.parse().unwrap_or_default();
        let Some(today) =
            day_at(effective_now, &tz).or_else(|| day_at(effective_now, &TimeZone::default()))
        else {
            return Ok(Written::Withdrawn);
        };
        let local_due_date = match candidate.due_millis {
            Some(ms) => day_at(ms, &tz)
                .or_else(|| day_at(ms, &TimeZone::default()))
                .unwrap_or_else(|| candidate.due_date.clone()),
            None => candidate.due_date.clone(),
        };
        if classify_due_reminder(&today, &local_due_date) != Some(kind) {
            return Ok(Written::Withdrawn);
        }
        let link = self.settings().server_url().at(&format!(
            "/w/{}/boards/{}/-/{}",
            candidate.workspace_id, candidate.board_id, candidate.card_id
        ));
        let language = Language::first_of([
            Language::written_in(&titles.user_language),
            Language::written_in(&candidate.user_language),
        ]);
        let content = Content::due_reminder(
            &link,
            language,
            &DueReminderMail {
                card_title: &titles.card,
                board_title: &titles.board,
                due_date: &local_due_date,
                kind,
            },
        );
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content,
            },
            None,
        ))
    }
}

/// The payload of a due reminder: what the card is found by, and its due point as the
/// sweep read it, which must still be its own. No title: they are read as it is written.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReminderMail {
    workspace_id: String,
    board_id: String,
    card_id: String,
    due_date: String,
    due_millis: Option<i64>,
    /// The due day in the assignee's time zone, which the message names.
    local_due_date: String,
    reminder: String,
    language: String,
}
