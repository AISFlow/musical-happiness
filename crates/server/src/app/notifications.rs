//! What a person is told inside the application: their list, as they read it now, and
//! the working off of whom a change may be told to.
//!
//! A notification is made, and listed, only for somebody who reads what it is about
//! at that moment, or may join its open board to read it ([`App::places_read_by`]):
//! once when the list of the store is worked off ([`tend`]), and again each time its
//! reader lists it ([`App::notifications`]). Who is given a card comes to watch it
//! then, if they read it ([`settle`]).
//! What they do not read then, because it is gone, in the trash, another's now or
//! behind a sign-in their session does not open, is listed as something they cannot
//! see: no title, no place, no name. Nobody is told of what they switched off
//! (`notifyMentions` and the others of their settings), and each connection of theirs
//! is told when what it sees of their notifications changed (`Hub::notifications_changed`).

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    ContainerKind, Notification, NotificationFilter, NotificationKind, SearchKind, Session,
};
use fvoci_store::{
    NotificationEvent, NotificationLimits, NotificationReader, StoredNotification, Told,
};

mod places;
mod webhooks;

use super::sso::Asker;
use super::{App, ListPage};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::metrics::{Job, JobOutcome, NotificationSettled};
use crate::scheduler::RecurringTask;

pub(super) use places::{Entry, Named, Seen};
use places::{add_seen, as_seen};

/// An hour, in milliseconds.
const HOUR_MILLIS: i64 = 60 * 60 * 1000;
/// The bounds a notification is made within: what happens to one card or page, of one
/// kind, within an hour of the first of it is one notification (a mention taken out
/// and put back, a card given again, the comments of a busy card); a hundred new ones
/// from one person to another within the hour, the rest joining only those; and ten
/// thousand to a person.
pub(super) const LIMITS: NotificationLimits = NotificationLimits {
    same_within_millis: HOUR_MILLIS,
    most_made_by_one: 100,
    made_within_millis: HOUR_MILLIS,
    most_of_a_person: 10_000,
};
/// How long a notification is kept after it was read: ninety days.
const READ_KEPT_MILLIS: i64 = 90 * 24 * 60 * 60 * 1000;
/// How often the list of whom to tell is worked off.
const UPKEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
/// How many rows of the list one round reads, and how many rounds one run works off
/// at most: the rest is the next run's, a second later.
const ROUND: i64 = 200;
/// See [`ROUND`].
const ROUNDS_A_RUN: usize = 5;
/// How long a row that could not be worked off waits for its next try, at first and
/// at most; doubled with every failure in a row.
const FIRST_RETRY_MILLIS: i64 = 5_000;
/// See [`FIRST_RETRY_MILLIS`].
const LONGEST_RETRY_MILLIS: i64 = 10 * 60 * 1000;

impl App {
    /// A page of what the session's user was told that `filter` takes, in every
    /// organization the session opens, the newest first. Each is asked again whether
    /// the user reads what it is about, as the session opens it: one they do not read
    /// now has no subject, and is left out where `filter` asks for a kind, as it says
    /// none.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a fact cannot be read: that is no "cannot see".
    pub async fn notifications(
        &self,
        session: &Session,
        filter: NotificationFilter,
        page: ListPage,
    ) -> Result<Vec<Notification>, AppError> {
        let user_id = session.user_id.as_str();
        let stored = self
            .store()
            .notifications_found(reader(session.into()), filter, page.paging())
            .await?;
        let mut places: HashMap<&str, Seen> = HashMap::new();
        let org_ids: HashSet<&str> = stored.iter().map(|told| told.org_id.as_str()).collect();
        for org_id in org_ids {
            let org_app = self.in_organization(org_id)?;
            let of_blocks: Vec<&StoredNotification> = stored
                .iter()
                .filter(|told| {
                    told.org_id == org_id
                        && !matches!(
                            told.kind,
                            NotificationKind::MeetingUpcoming
                                | NotificationKind::AddedToContainer
                                | NotificationKind::FormQuotaReached
                                | NotificationKind::WebhookDisabled
                        )
                })
                .collect();
            if !of_blocks.is_empty() {
                let named: Vec<Named<'_>> = of_blocks
                    .iter()
                    .map(|told| Named {
                        block_id: &told.block_id,
                        source_id: &told.source_id,
                    })
                    .collect();
                let read = org_app
                    .places_read_by(user_id, Entry::Session(session.into()), &named)
                    .await?;
                add_seen(&mut places, of_blocks, read);
            }
            let of_meetings = stored
                .iter()
                .filter(|told| {
                    told.org_id == org_id && told.kind == NotificationKind::MeetingUpcoming
                })
                .collect::<Vec<_>>();
            if !of_meetings.is_empty() {
                let ids: Vec<&str> = of_meetings.iter().map(|t| t.block_id.as_str()).collect();
                let read = org_app
                    .meeting_places_read_by(user_id, Entry::Session(session.into()), &ids)
                    .await?;
                add_seen(&mut places, of_meetings, read);
            }
            let of_containers = stored
                .iter()
                .filter(|told| {
                    told.org_id == org_id && told.kind == NotificationKind::AddedToContainer
                })
                .collect::<Vec<_>>();
            if !of_containers.is_empty() {
                let ids: Vec<&str> = of_containers
                    .iter()
                    .map(|t| t.container_id.as_str())
                    .collect();
                let read = org_app
                    .container_places_read_by(user_id, Entry::Session(session.into()), &ids)
                    .await?;
                add_seen(&mut places, of_containers, read);
            }
            self.place_form_quota_notifications(session, org_id, &org_app, &stored, &mut places)
                .await?;
            self.place_webhook_notifications(session, org_id, &stored, &mut places)
                .await?;
        }
        Ok(as_seen(&stored, places, filter))
    }

    /// How many notifications the asker has not read, in every organization their
    /// session opens: those they cannot see any more among them, until they are read.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn unread_notifications(&self, asker: Asker<'_>) -> Result<i64, AppError> {
        Ok(self
            .store()
            .unread_notifications_of_user(reader(asker))
            .await?)
    }

    /// Marks a notification of the asker as read.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for a notification that is not the asker's, as for
    /// one that is not there, and for one of an organization their session does not
    /// open.
    pub async fn read_notification(
        &self,
        asker: Asker<'_>,
        notification_id: &str,
    ) -> Result<(), AppError> {
        let Some(org_id) = self
            .store()
            .read_notification(reader(asker), notification_id, now_millis())
            .await?
        else {
            return Err(AppError::not_found("notification"));
        };
        self.ws()
            .notifications_changed(asker.user_id, &[&org_id])
            .await;
        Ok(())
    }

    /// Marks as read every notification of the asker whose latest happened up to
    /// `through`, in the organizations their session opens.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the statement fails.
    pub async fn read_notifications(&self, asker: Asker<'_>, through: i64) -> Result<(), AppError> {
        let read = self
            .store()
            .read_notifications_of_user(reader(asker), through, now_millis())
            .await?;
        let org_ids: Vec<&str> = read.keys().map(String::as_str).collect();
        self.ws()
            .notifications_changed(asker.user_id, &org_ids)
            .await;
        Ok(())
    }

    /// Forgets the notifications of every organization that were read more than
    /// ninety days ago. It takes the housekeeping's reach itself; what fails is
    /// logged, and left for the next run.
    pub async fn forget_old_notifications(&self) {
        #[expect(clippy::disallowed_methods, reason = "scheduled notification purge")]
        let app = self.housekeeping();
        if let Err(error) = app.require_server_lock() {
            tracing::warn!(%error, "the notifications read long ago are not forgotten");
            return;
        }
        let read_before = now_millis().saturating_sub(READ_KEPT_MILLIS);
        match app.store().forget_read_notifications(read_before).await {
            Ok(0) => {}
            Ok(forgotten) => tracing::info!(forgotten, "forgot notifications read long ago"),
            Err(error) => tracing::error!(%error, "unable to forget notifications read long ago"),
        }
    }
}

/// The asker as the store reads their notifications: with the session they ask by.
pub(super) fn reader(asker: Asker<'_>) -> NotificationReader<'_> {
    NotificationReader {
        user_id: asker.user_id,
        making: asker.making,
    }
}

/// When a row that failed for the `attempts`-th time in a row is tried again.
fn retry_at(now: i64, attempts: i64) -> i64 {
    let doublings = u32::try_from(attempts.clamp(0, 16)).unwrap_or(16);
    let wait = FIRST_RETRY_MILLIS
        .saturating_mul(2_i64.saturating_pow(doublings))
        .min(LONGEST_RETRY_MILLIS);
    now.saturating_add(wait)
}

const fn search_kind_of_container(kind: ContainerKind) -> SearchKind {
    match kind {
        ContainerKind::Board => SearchKind::Card,
        ContainerKind::Wiki => SearchKind::Page,
        ContainerKind::Course => SearchKind::Unit,
        ContainerKind::Diary => SearchKind::Entry,
        ContainerKind::Journal => SearchKind::JournalEntry,
        ContainerKind::Trip => SearchKind::Trip,
    }
}

/// Whether the recipient still reads what `event` happened in (`Entry::Standing`).
async fn reads_it(app: &App, event: &NotificationEvent) -> Result<bool, AppError> {
    if event.kind == NotificationKind::WebhookDisabled {
        return Ok(app
            .webhook_places_read_by(
                &event.org_id,
                &event.recipient_id,
                Entry::Standing,
                &[&event.block_id],
            )
            .await?
            .first()
            .and_then(Option::as_ref)
            .is_some());
    }
    if event.kind == NotificationKind::AddedToContainer {
        return Ok(app
            .in_organization(&event.org_id)?
            .container_places_read_by(&event.recipient_id, Entry::Standing, &[&event.container_id])
            .await?
            .first()
            .and_then(Option::as_ref)
            .is_some());
    }
    let named = Named {
        block_id: &event.block_id,
        source_id: &event.source_id,
    };
    Ok(app
        .in_organization(&event.org_id)?
        .places_read_by(&event.recipient_id, Entry::Standing, &[named])
        .await?
        .first()
        .and_then(Option::as_ref)
        .is_some_and(|seen| seen.holds(&named)))
}

/// Whether the person of `event`, who reads what it happened in, is told of it:
/// somebody else did it, or an agent of theirs through a token that tells them (only
/// such a token's rows name them as its doer), processing is not suspended for the
/// recipient (PIPA Art. 37), and the person did not switch its kind off.
async fn tells(app: &App, event: &NotificationEvent) -> Result<bool, AppError> {
    if event.actor_id == event.recipient_id && event.actor_token_name.is_none() {
        return Ok(false);
    }
    if app
        .store()
        .is_processing_suspended(&event.recipient_id)
        .await?
    {
        return Ok(false);
    }
    let settings = app.store().get_user_settings(&event.recipient_id).await?;
    Ok(settings.notifies(event.kind))
}

/// Works off one row of the list: the person is told if they read what it is about
/// ([`reads_it`]) and are to be told ([`tells`]), and the row is dropped otherwise.
/// Who reads a card they were given watches it from then on, told of it or not: nobody
/// comes to watch, or to know the identifier of, what they do not read. Recipients whose
/// processing is suspended (PIPA Art. 37) neither receive notifications nor gain new
/// auto-watch subscriptions. Each connection of theirs is told of what it sees change.
async fn settle(app: &App, event: &NotificationEvent) -> Result<(), AppError> {
    if app
        .store()
        .is_processing_suspended(&event.recipient_id)
        .await?
    {
        if app.store().drop_notification_event(event).await? {
            app.metrics()
                .notification_settled(NotificationSettled::NotTold);
        }
        return Ok(());
    }
    let reads = reads_it(app, event).await?;
    if reads && event.kind == NotificationKind::Assignment {
        app.in_organization(&event.org_id)?
            .store()
            .watch_given(&event.block_id, &event.recipient_id)
            .await?;
    }
    let settled = if reads && tells(app, event).await? {
        match app.store().tell_of(event, now_millis(), LIMITS).await? {
            Told::Made(_) => Some(NotificationSettled::Made),
            Told::Joined(_) => Some(NotificationSettled::Joined),
            Told::Counted(_) => Some(NotificationSettled::Counted),
            Told::OverTheLimit => Some(NotificationSettled::OverTheLimit),
            Told::NotedAgain => None,
        }
    } else if app.store().drop_notification_event(event).await? {
        Some(NotificationSettled::NotTold)
    } else {
        None
    };
    let Some(settled) = settled else {
        return Ok(());
    };
    app.metrics().notification_settled(settled);
    if matches!(
        settled,
        NotificationSettled::Made | NotificationSettled::Joined
    ) {
        app.ws()
            .notifications_changed(&event.recipient_id, &[&event.org_id])
            .await;
    }
    Ok(())
}

/// Works off the rows that are due, a few rounds of them. A row that fails is tried
/// again later and later, and the others are worked off all the same. Says whether
/// every row that was due was settled.
async fn work_off(app: &App) -> Result<JobOutcome, AppError> {
    let mut outcome = JobOutcome::Done;
    for _ in 0..ROUNDS_A_RUN {
        let now = now_millis();
        let events = app.store().due_notification_events(now, ROUND).await?;
        if events.is_empty() {
            break;
        }
        for event in &events {
            if let Err(error) = settle(app, event).await {
                tracing::warn!(
                    %error,
                    attempts = event.attempts.saturating_add(1),
                    "a person could not be told of a change; it is tried again later"
                );
                app.store()
                    .notification_event_failed(event, retry_at(now, event.attempts))
                    .await?;
                outcome = JobOutcome::Failed;
            }
        }
    }
    Ok(outcome)
}

/// Works off whom the changes so far may be told to, once, now: what the server's
/// task does every interval, for a server that holds the lock. One run at a time: a
/// second one waits for the first. The server does it by itself while it serves;
/// this is for its tests.
///
/// Every call is counted as a run of the job `tell_people`: failed if this process does
/// not hold the lock of the server, if the list could not be read or written, or if a
/// row that was due could not be settled (it is tried again later).
pub async fn tend(app: &App) {
    let _turn = app.inner.telling.lock().await;
    #[expect(clippy::disallowed_methods, reason = "notification dispatch job")]
    let app = app.housekeeping();
    let outcome = if app.holds_server_lock() {
        work_off(&app).await.unwrap_or_else(|error| {
            tracing::error!(%error, "the list of whom to tell could not be worked off");
            JobOutcome::Failed
        })
    } else {
        JobOutcome::Failed
    };
    app.metrics().job_ran(Job::TellPeople, outcome);
}

/// Starts the task that works off whom to tell ([`tend`]); `None` where it is worked
/// off only when it is called.
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    if app.config().notifications_by_hand {
        return None;
    }
    let app = app.clone();
    Some(RecurringTask::spawn_starting_now(
        "tellPeople",
        UPKEEP_INTERVAL,
        move || {
            let app = app.clone();
            async move { tend(&app).await }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_that_failed_waits_twice_as_long_each_time_up_to_ten_minutes() {
        assert_eq!(retry_at(1000, 0), 6000);
        assert_eq!(retry_at(1000, 1), 11_000);
        assert_eq!(retry_at(0, 20), LONGEST_RETRY_MILLIS);
        assert_eq!(retry_at(0, -1), FIRST_RETRY_MILLIS);
    }
}
