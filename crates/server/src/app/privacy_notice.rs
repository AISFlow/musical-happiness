//! The yearly notice of how an account's personal data was collected, used and given
//! (PIPA Article 20-2), and the links the law's notices point to.
//!
//! A sweep reads the accounts by identifier, a window at a time, and claims those owed
//! the notice of the calendar year (UTC) in the transaction that records it
//! (`Store::claim_privacy_notices`): never more than the invitation queue has room for
//! beyond half of its places, so that invitations and due reminders always have theirs.
//! Each claimed notice is mailed in the background, and asked again whether it stands
//! (the account still owed it) before it is written. An account is owed the notice once
//! it is a year old ([`NOTICE_AGE`]): a year of use is what the notice reports on.
//!
//! The claim is the record: a notice the queue loses with a stopped server is not sent
//! again that year, and the person reads it all in their account's settings at any time.
//! With `annual_privacy_notice` on, the server sweeps every hour, and rests a day after
//! a sweep that read every account; the operator's command on the administration socket
//! runs one sweep now, from where the operator's last one stopped.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::PersonalDataPackage;
use fvoci_store::{NOTICE_WINDOW_MOST, NoticeClaim, NoticeRecipient};

use super::App;
use super::language::Language;
use super::mail::{AnnualNotice, Content, Letter, PrivacyContact, Queued};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// How often the server looks for accounts owed the notice, while it is on.
const NOTICE_INTERVAL: Duration = Duration::from_hours(1);

/// How long the server rests after a sweep that read every account: an account turns a
/// year old by the day.
const NOTICE_REST_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// How old an account is when it is first owed the notice: a year of use.
const NOTICE_AGE: i64 = 365 * 24 * 60 * 60 * 1000;

/// The most windows of [`NOTICE_WINDOW_MOST`] accounts one sweep reads: 50,000
/// accounts, past which the next sweep goes on from where it stopped.
const NOTICE_MOST_WINDOWS: usize = 100;

/// The privacy policy and the server, as absolute URLs: where the law's notices send a
/// person to read the policy or to ask the operator.
#[derive(Debug, Clone)]
pub(crate) struct PrivacyLinks {
    policy: Option<String>,
    server: String,
}

impl PrivacyLinks {
    /// The links as a mail's notice names them.
    pub(crate) fn contact(&self) -> PrivacyContact<'_> {
        PrivacyContact {
            policy: self.policy.as_deref(),
            server: &self.server,
        }
    }
}

/// What one sweep did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoticeSweep {
    /// The calendar year (UTC) whose notices it claimed.
    pub(crate) year: i32,
    /// How many notices it claimed and queued.
    pub(crate) queued: u64,
    /// Whether it read every account to the last: not when the mail queue had no room
    /// left, nor past [`NOTICE_MOST_WINDOWS`] windows.
    pub(crate) complete: bool,
    /// The account after which the next sweep reads where this one stopped; `None`
    /// from the first (and once it read every account).
    pub(crate) next_after: Option<String>,
}

/// What the checks of one notice's delivery read, and the address its message was
/// written to: the message is written once, and an attempt after the account's address
/// changed would take it to the old one.
#[derive(Debug, Default)]
struct NoticeTurn {
    /// Whom the last check found the notice goes to, for the message to be written to.
    read: Option<NoticeRecipient>,
    /// The address the message was written to, once it was.
    written_to: Option<String>,
}

impl NoticeTurn {
    /// Keeps `recipient`, as a check read it, and says whether the notice still stands:
    /// the account is still owed it and, once the message is written, still has the
    /// address it was written to.
    fn stands(&mut self, recipient: Option<NoticeRecipient>) -> bool {
        let stands = recipient.as_ref().is_some_and(|now| {
            self.written_to
                .as_ref()
                .is_none_or(|written_to| *written_to == now.email)
        });
        self.read = recipient;
        stands
    }

    /// The recipient the last check read, for the message to be written to now, whose
    /// address is kept as the one it was written to.
    fn take_to_write(&mut self) -> Option<NoticeRecipient> {
        let recipient = self.read.take();
        if let Some(recipient) = &recipient {
            self.written_to = Some(recipient.email.clone());
        }
        recipient
    }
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
/// `annual_privacy_notice` or outgoing mail is off.
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    let config = app.config();
    if !config.legal.annual_privacy_notice || !config.mail_enabled() {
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
        .map_err(|_| AppError::internal("current timestamp is outside supported years"))
}

impl App {
    /// The privacy policy (`privacy_url`) as an absolute URL, a path of the server read
    /// at `server_url`, and the server's own address.
    pub(crate) fn privacy_links(&self) -> PrivacyLinks {
        let server = self.settings().server_url();
        let policy = self.settings().legal().privacy.as_ref().map(|url| {
            let url = url.as_str();
            if url.starts_with('/') {
                server.at(url)
            } else {
                url.to_owned()
            }
        });
        PrivacyLinks {
            policy,
            server: server.as_str().to_owned(),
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
    /// 404, as for a route that is not there, while outgoing mail is off; an error if
    /// the server lock is not held or a query fails, after which the notices claimed
    /// before it are still sent.
    pub(crate) async fn send_privacy_notices(
        &self,
        now: i64,
        after: Option<String>,
    ) -> Result<NoticeSweep, AppError> {
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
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
    /// `after`, a window at a time, while the queue has room, for up to
    /// [`NOTICE_MOST_WINDOWS`] windows.
    async fn sweep_privacy_notices(
        &self,
        now: i64,
        mut after: Option<String>,
    ) -> Result<NoticeSweep, AppError> {
        #[expect(clippy::disallowed_methods, reason = "the yearly privacy notice")]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let year = year_of(now)?;
        let window_most = usize::try_from(NOTICE_WINDOW_MOST).unwrap_or(usize::MAX);
        let mut queued = 0_u64;
        let mut complete = false;
        for _ in 0..NOTICE_MOST_WINDOWS {
            // A full queue stops the sweep where it is: the next goes on from there.
            let places = app.inner.mail.queue_privacy_notices(window_most);
            if places.is_empty() {
                break;
            }
            let batch = app
                .store()
                .claim_privacy_notices(NoticeClaim {
                    year,
                    after: after.as_deref(),
                    window: NOTICE_WINDOW_MOST,
                    most: places.len(),
                    made_before: now.saturating_sub(NOTICE_AGE),
                    now,
                })
                .await?;
            // The places the claim found nobody for are given back as they drop.
            for (user_id, place) in batch.claimed.into_iter().zip(places) {
                app.mail_privacy_notice(place, user_id, year);
                queued += 1;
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

    /// Mails the notice of `year` claimed for `user_id`, in the background, while the
    /// account is still owed it when its turn comes, and, once the message is written,
    /// while the account's address is still the one it was written to.
    fn mail_privacy_notice(&self, place: Queued, user_id: String, year: i32) {
        let app = self.clone();
        let links = self.privacy_links();
        let settings = self.settings().server_url().at("/?settings=privacy");
        // What `still` read is what `write` writes: it is asked first, by the kind.
        let read: Arc<Mutex<NoticeTurn>> = Arc::default();
        let written = Arc::clone(&read);
        self.spawn_background(async move {
            let outcome = place
                .deliver(
                    &app.inner.mail,
                    || {
                        let recipient = written.lock().expect("lock poisoned").take_to_write();
                        async move {
                            let recipient = recipient.ok_or_else(|| {
                                AppError::internal("a yearly notice written before it was asked")
                            })?;
                            let notice = AnnualNotice {
                                year,
                                sources: &recipient.sources,
                                settings: &settings,
                                contact: links.contact(),
                            };
                            let language = Language::written_in(&recipient.language);
                            Ok::<Letter, AppError>(Letter {
                                content: Content::annual_privacy_notice(&notice, language),
                                to: recipient.email,
                            })
                        }
                    },
                    || {
                        let app = app.clone();
                        let user_id = user_id.clone();
                        let read = Arc::clone(&read);
                        async move {
                            let recipient =
                                app.store().privacy_notice_recipient(&user_id, year).await?;
                            Ok::<bool, AppError>(
                                read.lock().expect("lock poisoned").stands(recipient),
                            )
                        }
                    },
                )
                .await;
            if let Err(error) = outcome {
                tracing::warn!(%error, "unable to deliver a yearly privacy notice");
            }
        });
    }
}
