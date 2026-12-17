//! Periodic server housekeeping: session cleanup, trash purge, file/object sweeps, and uploads.

use std::time::Duration;

use crate::app::App;
use crate::auth;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;

/// How often sessions that have ended are deleted. They are not accepted from the moment
/// they end; removing them is housekeeping.
const CLEAN_UP_SESSIONS_INTERVAL: Duration = Duration::from_hours(1);

/// How often the trash is looked through for what has been in it for too long.
const PURGE_TRASH_INTERVAL: Duration = Duration::from_hours(1);

/// How often expired TUS uploads, reservations, and orphaned S3 multiparts are swept.
const CLEAN_UP_UPLOADS_INTERVAL: Duration = Duration::from_mins(5);

/// Does the server's housekeeping once, now: what its periodic tasks do, each with the
/// reach it takes for itself, over every organization. The server does it by itself
/// while it serves; this is for its tests.
pub async fn keep_house(app: &App) {
    let _ = clean_up_sessions(app).await;
    app.end_lapsed_former_providers().await;
    app.erase_due_accounts().await;
    if let Err(error) = app.notify_upcoming_meetings(auth::now_millis()).await {
        tracing::warn!(%error, "upcoming course meeting notifications were not sent");
    }
    if let Err(error) = app.notify_due_reminders(auth::now_millis()).await {
        tracing::warn!(%error, "due-date reminder notifications were not sent");
    }
    // What became of each job is the metrics' to count, where the tasks run them.
    let _ = purge_trash(app).await;
    let _ = collect_unreferenced_files(app).await;
    let _ = remove_doomed_objects(app).await;
    clean_up_uploads(app).await;
}

/// Deletes the sessions that have ended: unused for the idle limit, or past their
/// absolute limit. What such a session still has open is closed. Then deletes the
/// registrations that were not confirmed in time, and forgets old mail events.
async fn clean_up_sessions(app: &App) -> JobOutcome {
    #[expect(clippy::disallowed_methods, reason = "scheduled session cleanup")]
    let app = &app.housekeeping();
    if let Err(error) = app.require_server_lock() {
        tracing::warn!(%error, "the sessions that ended are not cleaned up");
        return JobOutcome::Failed;
    }
    let now = auth::now_millis();
    let sessions = match app.clean_up_sessions(now).await {
        Ok(0) => JobOutcome::Done,
        Ok(ended) => {
            tracing::debug!(ended, "removed sessions that had ended");
            JobOutcome::Done
        }
        Err(error) => {
            tracing::error!(%error, "unable to clean up the sessions");
            JobOutcome::Failed
        }
    };
    let signups = match app.remove_ended_signups(now).await {
        Ok(0) => JobOutcome::Done,
        Ok(removed) => {
            tracing::info!(removed, "removed registrations that were not confirmed");
            JobOutcome::Done
        }
        Err(error) => {
            tracing::error!(%error, "unable to remove the registrations that ended");
            JobOutcome::Failed
        }
    };
    let events = app.forget_old_mail_events(now).await;
    sessions.and(signups).and(events)
}

/// Removes for good what has been in the trash for longer than `trash_retention_days`,
/// boards and workspaces.
/// The objects of the files of the boards that go are doomed with their records, and
/// removed by [`remove_doomed_objects`].
async fn purge_trash(app: &App) -> JobOutcome {
    #[expect(clippy::disallowed_methods, reason = "scheduled trash purge")]
    let app = &app.housekeeping();
    if let Err(error) = app.require_server_lock() {
        tracing::warn!(%error, "the trash is not purged");
        return JobOutcome::Failed;
    }
    let now = auth::now_millis();
    let containers = match app.purge_trash(now).await {
        Ok(purged) => {
            if purged.records > 0 || purged.files > 0 {
                tracing::info!(
                    records = purged.records,
                    files = purged.files,
                    "removed old boards and blocks from the trash"
                );
            }
            JobOutcome::Done
        }
        Err(error) => {
            tracing::error!(%error, "unable to purge the trash");
            JobOutcome::Failed
        }
    };
    // A workspace in the trash goes as its boards do: they go into the trash with it
    // and from there for good, with their files doomed.
    let workspaces = match app.purge_workspaces(now).await {
        Ok(done) => {
            if done.records > 0 || done.files > 0 {
                tracing::info!(
                    records = done.records,
                    files = done.files,
                    "removed old workspaces from the trash"
                );
            }
            JobOutcome::from_left(done.failed)
        }
        Err(error) => {
            tracing::error!(%error, "unable to purge the workspaces in the trash");
            JobOutcome::Failed
        }
    };
    containers.and(workspaces)
}

/// Removes the records of the files that no block, live or in the trash, has shown for
/// as long as the trash keeps what is deleted. Their objects
/// are doomed with them, and removed by [`remove_doomed_objects`].
async fn collect_unreferenced_files(app: &App) -> JobOutcome {
    #[expect(clippy::disallowed_methods, reason = "scheduled orphan file sweep")]
    let app = &app.housekeeping();
    if let Err(error) = app.require_server_lock() {
        tracing::warn!(%error, "the files no block shows are not collected");
        return JobOutcome::Failed;
    }
    match app.collect_unreferenced_files(auth::now_millis()).await {
        Ok(files) => {
            if files > 0 {
                tracing::info!(
                    files,
                    "removed the records of the files no block has shown for the grace period"
                );
            }
            JobOutcome::Done
        }
        Err(error) => {
            tracing::error!(%error, "unable to collect the files no block shows");
            JobOutcome::Failed
        }
    }
}

/// Removes the objects of the file storage that are doomed, trying again later what
/// cannot be removed now.
async fn remove_doomed_objects(app: &App) -> JobOutcome {
    #[expect(clippy::disallowed_methods, reason = "scheduled object cleanup")]
    let app = &app.housekeeping();
    match app.remove_doomed_objects(auth::now_millis()).await {
        Ok(done) => {
            if done.removed > 0 || done.failed > 0 || done.kept > 0 {
                tracing::info!(
                    removed = done.removed,
                    failed = done.failed,
                    kept = done.kept,
                    "removed the doomed objects of the file storage"
                );
            }
            JobOutcome::from_left(done.failed + done.kept)
        }
        Err(error) => {
            tracing::error!(%error, "unable to remove the doomed objects");
            JobOutcome::Failed
        }
    }
}

/// Starts the task that deletes the sessions that have ended, the former providers
/// whose time ran out, and the registrations that were not confirmed in their seven
/// days, and erases the accounts whose wait to be deleted ran out. It runs once at the
/// start, so that a server that is restarted often still gets to it, and then every
/// interval.
pub(crate) fn start_session_clean_up(app: &App) -> RecurringTask {
    let app = app.clone();
    RecurringTask::spawn_starting_now("cleanUpSessions", CLEAN_UP_SESSIONS_INTERVAL, move || {
        let app = app.clone();
        async move {
            // The job's outcome is that of the sessions and the registrations: the
            // steps after them report none, and log what they could not do.
            let cleaned = clean_up_sessions(&app).await;
            app.end_lapsed_former_providers().await;
            app.erase_due_accounts().await;
            app.forget_old_notifications().await;
            app.run_periodic_upkeep().await;
            app.metrics().job_ran(Job::CleanUpSessions, cleaned);
        }
    })
}

/// Starts the task that purges the trash, collects the files no block shows and removes
/// the objects that are doomed, as [`start_session_clean_up`] does.
pub(crate) fn start_trash_purge(app: &App) -> RecurringTask {
    let app = app.clone();
    RecurringTask::spawn_starting_now("purgeTrash", PURGE_TRASH_INTERVAL, move || {
        let app = app.clone();
        async move {
            let purged = purge_trash(&app).await;
            // After the purge: what it removed for good shows its files no more.
            let collected = collect_unreferenced_files(&app).await;
            // After both: what they doomed is removed in the same run.
            let removed = remove_doomed_objects(&app).await;
            #[expect(clippy::disallowed_methods, reason = "hourly storage reconciliation")]
            if let Err(error) = app.housekeeping().reconcile_org_storage().await {
                tracing::error!(%error, "unable to reconcile org_storage counters");
            }
            app.metrics()
                .job_ran(Job::PurgeTrash, purged.and(collected).and(removed));
        }
    })
}

pub(crate) async fn clean_up_uploads(app: &App) {
    #[expect(clippy::disallowed_methods, reason = "scheduled upload cleanup")]
    let app = &app.housekeeping();
    let outcome = match app.sweep_uploads(auth::now_millis()).await {
        Ok(cleaned) => {
            if cleaned.removed > 0 {
                tracing::info!(
                    removed = cleaned.removed,
                    "threw away the upload sessions that ended"
                );
            }
            JobOutcome::from_left(cleaned.left)
        }
        Err(error) => {
            tracing::error!(%error, "unable to clean up the upload sessions");
            JobOutcome::Failed
        }
    };
    app.metrics().job_ran(Job::CleanUpUploads, outcome);
}

pub(crate) fn start_upload_clean_up(app: &App) -> RecurringTask {
    let app = app.clone();
    RecurringTask::spawn("cleanUpUploads", CLEAN_UP_UPLOADS_INTERVAL, move || {
        let app = app.clone();
        async move { clean_up_uploads(&app).await }
    })
}
