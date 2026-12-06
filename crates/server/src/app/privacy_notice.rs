//! The yearly notice of how an account's personal data was collected, used and given
//! (PIPA Article 20-2), and the links the law's notices point to.
//!
//! A sweep reads the accounts by identifier, a window at a time, and claims those owed
//! the notice of the calendar year (UTC), queuing each notice's message in the outbox
//! in the transaction that records the claim (`Store::claim_privacy_notices`): never
//! more than [`NOTICES_WAITING_MOST`] waiting at once, so that a sweep of every account
//! never fills the outbox; the notices go after every other message. Each is written
//! when its turn comes, of the account as it is then, and withdrawn if the account is
//! owed it no more or changed its address meanwhile. An account is owed the notice
//! once it is a year old ([`NOTICE_AGE`]): a year of use is what the notice reports on.
//!
//! What became of each notice is written to its claim with its message's outcome, in
//! one transaction: delivered when the mail server took it, refused when it refused it
//! for good or its address is on the suppression list, and the year's notice is not
//! sent again to either. A message given up or withdrawn leaves the claim to wait, and
//! its account is owed the notice again by the next sweep that reads it. The notice
//! says what was given to third parties as the operator tells it
//! (`privacy_notice_provision`): without that, no notice is sent.
//!
//! With `annual_privacy_notice` on, the server sweeps every five minutes while a sweep
//! stops short (the outbox had as many notices waiting as it may), and rests a day
//! after a sweep that read every account; the operator's command on the administration
//! socket runs one sweep now, from where the operator's last one stopped.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{MailLane, PersonalDataPackage};
use fvoci_store::{ClaimedMail, NOTICE_WINDOW_MOST, NoticeClaim};
use serde::Serialize;

use super::App;
use super::language::Language;
use super::mail::{AnnualNotice, Content, Letter, PrivacyContact, Provision, Written};
use crate::auth::now_millis;
use crate::config::NoticeProvision;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// How often the server looks for accounts owed the notice, while it is on: a sweep
/// that stopped for room goes on this soon after, as the outbox empties.
const NOTICE_INTERVAL: Duration = Duration::from_mins(5);

/// How long the server rests after a sweep that read every account: an account turns a
/// year old by the day.
const NOTICE_REST_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// How old an account is when it is first owed the notice: a year of use.
const NOTICE_AGE: i64 = 365 * 24 * 60 * 60 * 1000;

/// The most windows of [`NOTICE_WINDOW_MOST`] accounts one sweep reads: 50,000
/// accounts, past which the next sweep goes on from where it stopped.
const NOTICE_MOST_WINDOWS: usize = 100;

/// The most yearly notices that wait in the outbox at once: a sweep stops once as many
/// wait, and the next goes on from there. At one message a second, the notices that
/// wait leave within the quarter of an hour of a sweep or two.
pub const NOTICES_WAITING_MOST: i64 = 1000;

/// The privacy policy and the server, as absolute URLs: where the law's notices send a
/// person to read the policy or to ask the operator; and what the yearly notice says
/// was given to third parties.
#[derive(Debug, Clone)]
pub(crate) struct PrivacyLinks {
    policy: Option<String>,
    server: String,
    provision: Option<Provision>,
}

impl PrivacyLinks {
    /// The links as a mail's notice names them.
    pub(crate) fn contact(&self) -> PrivacyContact<'_> {
        PrivacyContact {
            policy: self.policy.as_deref(),
            server: &self.server,
        }
    }

    /// What the yearly notice says was given to third parties, its record as an
    /// absolute URL; `None` while the operator has not said (`privacy_notice_provision`).
    fn provision(&self) -> Option<&Provision> {
        self.provision.as_ref()
    }
}

/// What one sweep did, as the operator's command answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeSweep {
    /// The calendar year (UTC) whose notices it claimed.
    pub year: i32,
    /// How many notices it claimed and queued.
    pub queued: u64,
    /// Whether it read every account to the last: not when the outbox had as many
    /// notices waiting as it may, nor past [`NOTICE_MOST_WINDOWS`] windows.
    pub complete: bool,
    /// The account after which the next sweep reads where this one stopped; `None`
    /// from the first (and once it read every account).
    pub next_after: Option<String>,
}

/// Where the server's own sweeps stand: the year they are of, where the next goes on
/// from, and when the last one that read every account ended.
#[derive(Debug, Default)]
struct Progress {
    year: i32,
    after: Option<String>,
    finished_at: Option<i64>,
}

/// Starts the server's own sweeps of the yearly notice; `None` while
/// `annual_privacy_notice` or outgoing mail is off, or `privacy_notice_provision` is
/// not set (which the configuration's check warned of at start).
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    let config = app.config();
    if !config.legal.annual_privacy_notice
        || !config.mail_enabled()
        || app.settings().legal().provision.is_none()
    {
        return None;
    }
    let app = app.clone();
    let progress: Arc<Mutex<Progress>> = Arc::default();
    Some(RecurringTask::spawn_starting_now(
        "privacyNotices",
        NOTICE_INTERVAL,
        move || {
            let app = app.clone();
            let progress = Arc::clone(&progress);
            async move { app.privacy_notice_upkeep(&progress).await }
        },
    ))
}

/// The calendar year, in UTC, of `millis`.
fn year_of(millis: i64) -> Result<i32, AppError> {
    jiff::Timestamp::from_millisecond(millis)
        .map(|time| i32::from(jiff::tz::TimeZone::UTC.to_datetime(time).year()))
        .map_err(|error| AppError::internal(format!("the time {millis} has no year: {error}")))
}

impl App {
    /// The privacy policy (`privacy_url`) and the record of what was given to third
    /// parties (`privacy_notice_provision`) as absolute URLs, a path of the server read
    /// at `server_url`, and the server's own address.
    pub(crate) fn privacy_links(&self) -> PrivacyLinks {
        let server = self.settings().server_url();
        let absolute = |url: &str| {
            if url.starts_with('/') {
                server.at(url)
            } else {
                url.to_owned()
            }
        };
        let legal = self.settings().legal();
        PrivacyLinks {
            policy: legal.privacy.as_ref().map(|url| absolute(url.as_str())),
            server: server.as_str().to_owned(),
            provision: legal.provision.as_ref().map(|provision| match provision {
                NoticeProvision::None => Provision::None,
                NoticeProvision::Record(record) => Provision::Record(absolute(record.as_str())),
            }),
        }
    }

    /// The package with where its person asks for the processing to stop: the privacy
    /// policy, as an absolute URL.
    pub(crate) fn with_privacy_policy(
        &self,
        mut package: PersonalDataPackage,
    ) -> PersonalDataPackage {
        package.collection_notice.suspension_right.privacy_url = self.privacy_links().policy;
        package
    }

    /// Runs one sweep of the yearly notice at `now`, reading the accounts after
    /// `after` (from the first for `None`), whether or not `annual_privacy_notice` is
    /// on: what the operator's command does.
    ///
    /// # Errors
    ///
    /// 404, as for a route that is not there, while outgoing mail is off; 409 while
    /// `privacy_notice_provision` is not set; an error if the server lock is not held or
    /// a query fails, after which the notices claimed before it are still sent.
    pub async fn send_privacy_notices(
        &self,
        now: i64,
        after: Option<String>,
    ) -> Result<NoticeSweep, AppError> {
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
        }
        if self.settings().legal().provision.is_none() {
            return Err(AppError::conflict(
                "privacy_notice_provision is not set: the yearly notice must say what was \
                 given to third parties, \"none\" or the address of the record of it",
            ));
        }
        self.sweep_privacy_notices(now, after).await
    }

    async fn privacy_notice_upkeep(&self, progress: &Mutex<Progress>) {
        if !self.holds_server_lock() {
            return;
        }
        let now = now_millis();
        let Ok(year) = year_of(now) else {
            return;
        };
        let after = {
            let mut progress = progress.lock().expect("lock poisoned");
            if progress.year != year {
                *progress = Progress {
                    year,
                    ..Progress::default()
                };
            }
            let rested = progress
                .finished_at
                .is_none_or(|finished| now.saturating_sub(finished) >= NOTICE_REST_MILLIS);
            if !rested {
                return;
            }
            progress.after.clone()
        };
        match self.sweep_privacy_notices(now, after).await {
            Ok(swept) => {
                if swept.queued > 0 {
                    tracing::info!(queued = swept.queued, year, "queued yearly privacy notices");
                }
                let mut progress = progress.lock().expect("lock poisoned");
                if swept.year == progress.year {
                    progress.finished_at = swept.complete.then_some(now);
                    progress.after = swept.next_after;
                }
            }
            Err(error) => tracing::error!(%error, "unable to send the yearly privacy notices"),
        }
    }

    /// Claims and queues the notices of the year of `now` for the accounts after
    /// `after`, a window at a time, while the outbox has room for them, for up to
    /// [`NOTICE_MOST_WINDOWS`] windows.
    async fn sweep_privacy_notices(
        &self,
        now: i64,
        mut after: Option<String>,
    ) -> Result<NoticeSweep, AppError> {
        #[expect(clippy::disallowed_methods, reason = "the yearly privacy notice")]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let _sweep_guard = self.inner.mail.privacy_notice_sweep().lock().await;
        let year = year_of(now)?;
        let mut queued = 0_u64;
        let mut complete = false;
        for _ in 0..NOTICE_MOST_WINDOWS {
            // A full outbox stops the sweep where it is: the next goes on from there.
            let room = app.notices_room(now).await?;
            if room == 0 {
                break;
            }
            let batch = app
                .store()
                .claim_privacy_notices(NoticeClaim {
                    year,
                    after: after.as_deref(),
                    window: NOTICE_WINDOW_MOST,
                    most: room,
                    made_before: now.saturating_sub(NOTICE_AGE),
                    now,
                })
                .await?;
            if !batch.claimed.is_empty() {
                queued += u64::try_from(batch.claimed.len()).unwrap_or(u64::MAX);
                app.wake_mail();
            }
            after = batch.next_after;
            if after.is_none() {
                complete = true;
                break;
            }
        }
        Ok(NoticeSweep {
            year,
            queued,
            complete,
            next_after: after,
        })
    }

    /// How many more yearly notices the outbox has room for at `now`
    /// ([`NOTICES_WAITING_MOST`]).
    async fn notices_room(&self, now: i64) -> Result<usize, AppError> {
        let waiting = self
            .store()
            .mail_outbox_depth(now)
            .await?
            .into_iter()
            .find(|depth| depth.lane == MailLane::Notices)
            .map_or(0, |depth| depth.waiting);
        Ok(usize::try_from(NOTICES_WAITING_MOST.saturating_sub(waiting)).unwrap_or(0))
    }

    /// Writes the notice `mail` as its turn comes, of the account as it is: withdrawn
    /// once the account is owed it no more (it is leaving, its processing was stopped,
    /// its notice of the year has an outcome) or its address is no more the one the
    /// notice was queued to, and once the operator no longer says what was given to
    /// third parties.
    pub(super) async fn write_privacy_notice(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        #[expect(clippy::disallowed_methods, reason = "the yearly privacy notice")]
        let app = self.housekeeping();
        let (Some(user_id), Some(year)) = (mail.user_id.as_deref(), mail.notice_year) else {
            return Ok(Written::Unreadable);
        };
        let Some(recipient) = app.store().privacy_notice_recipient(user_id, year).await? else {
            return Ok(Written::Withdrawn);
        };
        let links = app.privacy_links();
        let Some(provision) = links.provision() else {
            return Ok(Written::Withdrawn);
        };
        if recipient.email != mail.recipient {
            return Ok(Written::Withdrawn);
        }
        let settings = app.settings().server_url().at("/?settings=privacy");
        let notice = AnnualNotice {
            year,
            sources: &recipient.sources,
            settings: &settings,
            contact: links.contact(),
            provision,
        };
        let language = Language::written_in(&recipient.language);
        Ok(Written::Letter(
            Letter {
                content: Content::annual_privacy_notice(&notice, language)?,
                to: recipient.email,
            },
            None,
        ))
    }
}
