//! The reach of the server's housekeeping: the one place of the server that asks for
//! the rows of every organization; and the sweep of the temporary directories at the
//! start.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use fvoci_model::{ContainerKinds, TimeZone, add_days, day_at};
use fvoci_store::Tenant;
use tokio::fs;

use super::{App, Device};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::storage::WRITING_DIR;

/// Maximum candidate reviews read per round in [`App::notify_due_reviews`].
const REVIEW_NOTIFY_ROUND: i64 = 200;

/// Maximum rounds per [`App::notify_due_reviews`] invocation.
const REVIEW_NOTIFY_MAX_ROUNDS: usize = 10;

/// Maximum notifications kept per person (matches `notifications.rs`).
const MOST_NOTIFICATIONS_PER_USER: i64 = 10_000;

/// Statutory PIPA retention TTL for uninvited waitlist entries (180 days).
const WAITLIST_RETENTION_MILLIS: i64 = 180 * 24 * 60 * 60 * 1000;

/// Maximum expired waitlist rows purged per housekeeping sweep.
const WAITLIST_PURGE_BATCH: i64 = 500;

impl App {
    /// The server as its housekeeping uses it: reaching the rows of every organization.
    /// What the server throws away on nobody's behalf (sessions, uploads and temporary
    /// files that ended, what was in the trash too long) is looked for in all of them;
    /// as one organization, a clean-up would take what it does not see of the others
    /// for gone.
    ///
    /// Each job of the housekeeping takes this reach itself, whatever handle it is
    /// started with. Nothing that answers a request works through this.
    #[must_use]
    pub fn housekeeping(&self) -> Self {
        self.scoped(Tenant::System)
    }

    /// Removes the former providers whose time ran out (`oidc_former_provider_days`),
    /// of every organization, each recorded in its organization's audit log as the
    /// server's own doing. Until this runs such a one is read as none already. It
    /// takes the housekeeping's reach itself; what fails is logged, and left for the
    /// next run.
    pub async fn end_lapsed_former_providers(&self) {
        #[expect(clippy::disallowed_methods, reason = "scheduled provider cleanup")]
        let app = self.housekeeping();
        if let Err(error) = app.require_server_lock() {
            tracing::warn!(%error, "the former providers that lapsed are not removed");
            return;
        }
        match app
            .store()
            .end_lapsed_oidc_former_providers(now_millis())
            .await
        {
            Ok(0) => {}
            Ok(ended) => tracing::info!(ended, "removed former providers whose time ran out"),
            Err(error) => {
                tracing::error!(%error, "unable to remove the former providers that lapsed");
            }
        }
    }

    /// Removes for good the workspaces of every organization whose trash retention has
    /// elapsed at `now` (milliseconds since the Unix epoch), each in its organization,
    /// with what is in them. Uses the server's `trash_retention_days` when entitlements
    /// are off, and each organization's resolved `trash_retention_days` when on.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the workspaces to remove cannot be read.
    pub async fn purge_workspaces(&self, now: i64) -> Result<TrashPurged, AppError> {
        let fallback = self.config().trash_retention_millis();
        let mut done = TrashPurged::default();
        for (org_id, workspace_id) in self.store().workspaces_to_purge_due(now, fallback).await? {
            let purged = match self.store().for_org(&org_id) {
                Ok(store) => {
                    store
                        .purge_workspace_due(&workspace_id, now, fallback)
                        .await
                }
                Err(error) => Err(error),
            };
            match purged {
                Ok(purged) => {
                    self.remove_zeroed_blobs(&purged.zeroed_blob_paths).await;
                    done.records += purged.records;
                    done.files += purged.files.len();
                }
                Err(error) => {
                    tracing::error!(%error, org_id, workspace_id, "unable to purge a workspace");
                    done.failed += 1;
                }
            }
        }
        Ok(done)
    }

    /// Deletes the sessions that have ended by `now`, unused for the idle limit
    /// (`session_idle_days`) or past their absolute limit, and closes what each still has
    /// open. Returns how many ended.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the sessions cannot be deleted.
    pub async fn clean_up_sessions(&self, now: i64) -> Result<usize, AppError> {
        let idle_since = now.saturating_sub(self.config().session_idle_millis());
        let ended = self.store().clean_up_sessions(now, idle_since).await?;
        let count = ended.session_ids().len();
        self.ws().close(ended.into_scope());
        Ok(count)
    }

    /// Removes for good the boards and blocks whose trash retention has elapsed at `now`
    /// (server `trash_retention_days` when entitlements are off, each organization's
    /// resolved `trash_retention_days` when on), and dooms the objects of their files.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be purged; nothing went then.
    pub async fn purge_trash(&self, now: i64) -> Result<TrashPurged, AppError> {
        let fallback = self.config().trash_retention_millis();
        let purged = self.store().purge_trash_due(now, fallback).await?;
        self.remove_zeroed_blobs(&purged.zeroed_blob_paths).await;
        let dav_purged = self.store().purge_dav_trash_due(now, fallback, 200).await?;
        self.remove_zeroed_blobs(&dav_purged.zeroed_blob_paths)
            .await;
        Ok(TrashPurged {
            records: purged.records + dav_purged.deleted_nodes,
            files: purged.files.len() + dav_purged.zeroed_blob_paths.len(),
            failed: 0,
        })
    }

    /// Removes the records of unreferenced files whose grace period has elapsed at `now`
    /// (server `trash_retention_days` when entitlements are off, each organization's
    /// resolved `trash_retention_days` when on), and dooms their objects.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the files cannot be collected.
    pub async fn collect_unreferenced_files(&self, now: i64) -> Result<usize, AppError> {
        Ok(self
            .store()
            .collect_unreferenced_files_due(now, self.config().trash_retention_millis())
            .await?
            .len())
    }

    /// Recomputes `org_storage` (`used_bytes`, `reserved_bytes`) from the authoritative
    /// source tables across all organizations, fixes any drift, and exports the drift
    /// gauge and fix counter metrics.
    ///
    /// # Errors
    ///
    /// Returns `503` if this process does not hold the server lock, or store errors.
    pub async fn reconcile_org_storage(&self) -> Result<usize, AppError> {
        self.require_server_lock()?;
        let report = self.store().recompute_all_org_storage().await?;
        self.metrics()
            .record_storage_drift(report.total_abs_drift_bytes, report.orgs_fixed);
        if report.orgs_fixed > 0 {
            tracing::warn!(
                orgs_fixed = report.orgs_fixed,
                used_drift_bytes = report.used_drift_bytes,
                reserved_drift_bytes = report.reserved_drift_bytes,
                "fixed org_storage counter drift"
            );
        }
        Ok(usize::try_from(report.orgs_fixed).unwrap_or(usize::MAX))
    }

    /// Cleans up expired upload sessions and reaps expired storage reservations
    /// (`storage_reservations`), so reservations leaked by crashes or cancelled requests
    /// are reclaimed both at startup and on every periodic upload cleanup sweep.
    ///
    /// # Errors
    ///
    /// Returns `503` if this process does not hold the server lock, or the store's error
    /// if expired upload sessions cannot be read.
    pub async fn sweep_uploads(&self, now: i64) -> Result<super::uploads::CleanedUp, AppError> {
        let mut cleaned = self.clean_up_uploads(now).await?;
        match self.store().reap_expired_reservations(now).await {
            Ok(reaped) => {
                if reaped.count > 0 {
                    tracing::info!(
                        count = reaped.count,
                        bytes = reaped.bytes,
                        "reaped expired storage reservations"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(%error, "failed to reap expired storage reservations");
                cleaned.left += 1;
            }
        }
        Ok(cleaned)
    }

    /// Closes the connections of the database, waiting for those in use to be given back.
    pub async fn close(&self) {
        self.store().close().await;
    }

    /// Removes what the temporary directories hold that nothing will use: the parts of
    /// sessions that are gone, the directories of completions that were cut off, the
    /// copies of Anki decks' collections, the archives being exported, and the files the
    /// local storage was writing. Only for
    /// when no request is under way, as at the start, and only by the process that holds
    /// the lock of the server, with one server to the files directory and the
    /// temporary directory (`docs/configuration.md`). Returns how many it removed.
    ///
    /// # Errors
    ///
    /// Returns a 503 error if this process does not hold the lock of the server, and
    /// the store's error if the sessions cannot be read.
    pub async fn sweep_temporary_files(&self) -> Result<usize, AppError> {
        self.require_server_lock()?;
        let sessions: std::collections::HashSet<String> =
            self.store().upload_ids().await?.into_iter().collect();
        let mut removed = 0;
        let uploads = self.config().tmp_dir().join("uploads");
        for (name, path) in entries(&uploads).await {
            self.require_server_lock()?;
            if !sessions.contains(&name) && remove_entry(&path).await {
                removed += 1;
            }
        }
        for dir in ["tus-tails", "tus-local", "tus-imports"] {
            let root = self.config().tmp_dir().join(dir);
            for (name, path) in entries(&root).await {
                self.require_server_lock()?;
                let stem = name.split('.').next().unwrap_or(&name);
                if !sessions.contains(stem) && remove_entry(&path).await {
                    removed += 1;
                }
            }
        }
        // The copies of Anki decks' collections (`anki-<secret>/`, up to 256 MiB each)
        // that an import under way when the server stopped left behind.
        for (name, path) in entries(&self.config().tmp_dir()).await {
            self.require_server_lock()?;
            if name.starts_with(super::import::ANKI_WORK_PREFIX) && remove_entry(&path).await {
                removed += 1;
            }
        }
        for dir in ["tus-verify", "blob-streams", super::export::EXPORTS_DIR] {
            let root = self.config().tmp_dir().join(dir);
            for (_, path) in entries(&root).await {
                self.require_server_lock()?;
                if remove_entry(&path).await {
                    removed += 1;
                }
            }
        }
        if self.config().file_storage == "local" {
            let writing = Path::new(&self.config().file_storage_path).join(WRITING_DIR);
            for (_, path) in entries(&writing).await {
                self.require_server_lock()?;
                if remove_entry(&path).await {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    /// Creates `review_due` notifications for pending, un-notified reviews whose
    /// `scheduled_date` has reached each learner's local calendar day at `now`, marking
    /// `notified_at = now` atomically so each review notifies its owner at most once.
    ///
    /// Returns the number of notifications created. Runs under housekeeping's system
    /// scope and requires the server lock.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or a database query fails.
    pub async fn notify_due_reviews(&self, now: i64) -> Result<u64, AppError> {
        #[expect(clippy::disallowed_methods, reason = "scheduled review reminders")]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let utc_day = day_at(now, &TimeZone::default())
            .ok_or_else(|| AppError::internal("current timestamp is outside supported years"))?;
        let max_date = add_days(&utc_day, 1).unwrap_or(utc_day);

        let mut user_days: HashMap<String, String> = HashMap::new();
        let mut cursor: Option<(String, i64, String)> = None;
        let mut sent = 0_u64;

        for _ in 0..REVIEW_NOTIFY_MAX_ROUNDS {
            let after = cursor
                .as_ref()
                .map(|(date, created_at, id)| (date.as_str(), *created_at, id.as_str()));
            let batch = app
                .store()
                .due_unnotified_reviews(&max_date, after, REVIEW_NOTIFY_ROUND)
                .await?;
            if batch.is_empty() {
                break;
            }
            let reached_limit =
                i64::try_from(batch.len()).unwrap_or(i64::MAX) >= REVIEW_NOTIFY_ROUND;
            for candidate in &batch {
                let user_today = if let Some(day) = user_days.get(&candidate.user_id) {
                    day.as_str()
                } else {
                    // No device: the day of the zone of the settings, UTC for auto.
                    let computed = app
                        .user_today(&candidate.user_id, now, &Device::default())
                        .await?;
                    user_days
                        .entry(candidate.user_id.clone())
                        .or_insert(computed)
                        .as_str()
                };
                if candidate.scheduled_date.as_str() > user_today {
                    continue;
                }
                let enrolled = app
                    .in_organization(&candidate.org_id)?
                    .in_workspace(&candidate.workspace_id)
                    .reaching(ContainerKinds::COURSES)
                    .container_access(&candidate.user_id, &candidate.container_id)
                    .await?
                    .is_some_and(|access| {
                        access.has_membership()
                            && access.grant.reads()
                            && !access.container.is_template
                    });
                if !enrolled {
                    continue;
                }
                if app
                    .store()
                    .notify_due_review(candidate, now, MOST_NOTIFICATIONS_PER_USER)
                    .await?
                {
                    sent += 1;
                    app.ws()
                        .notifications_changed(&candidate.user_id, &[&candidate.org_id])
                        .await;
                }
            }
            if !reached_limit {
                break;
            }
            if let Some(last) = batch.last() {
                cursor = Some((
                    last.scheduled_date.clone(),
                    last.created_at,
                    last.id.clone(),
                ));
            }
        }
        Ok(sent)
    }

    /// Housekeeping entry point for [`App::notify_due_reviews`]: logs failures and leaves
    /// remaining work for the next run.
    pub async fn notify_due_reviews_upkeep(&self) {
        if self.config().notifications_by_hand || !self.holds_server_lock() {
            return;
        }
        match self.notify_due_reviews(now_millis()).await {
            Ok(0) => {}
            Ok(sent) => tracing::info!(sent, "sent due unit review notifications"),
            Err(error) => tracing::error!(%error, "unable to send due unit review notifications"),
        }
    }

    /// Purges expired `signup_waitlist` rows past the 180-day PIPA retention TTL in a
    /// bounded batch and logs a 0%-PII summary to `privacy_destruction_log`.
    ///
    /// # Errors
    ///
    /// Returns `503` if this process does not hold the server lock, or store errors.
    pub async fn purge_expired_waitlist(&self, now: i64) -> Result<u64, AppError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "scheduled PIPA waitlist retention"
        )]
        let app = self.housekeeping();
        app.require_server_lock()?;
        Ok(app
            .store()
            .purge_waitlist_due(now, WAITLIST_RETENTION_MILLIS, WAITLIST_PURGE_BATCH)
            .await?)
    }

    async fn purge_expired_waitlist_upkeep(&self) {
        if !self.holds_server_lock() {
            return;
        }
        match self.purge_expired_waitlist(now_millis()).await {
            Ok(0) => {}
            Ok(purged) => tracing::info!(purged, "purged expired waitlist entries past PIPA TTL"),
            Err(error) => tracing::error!(%error, "unable to purge expired waitlist entries"),
        }
    }

    /// Runs the periodic course-meeting, due-review, waitlist TTL, and daily product stats upkeep.
    pub(crate) async fn run_periodic_upkeep(&self) {
        if let Err(error) = self.notify_upcoming_meetings(now_millis()).await {
            tracing::warn!(%error, "upcoming course meeting notifications were not sent");
        }
        self.notify_due_reviews_upkeep().await;
        self.purge_expired_waitlist_upkeep().await;
        self.refresh_product_daily_stats_upkeep().await;
    }
}

/// The entries of a directory with their names; none if it cannot be read.
async fn entries(directory: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut listing = match fs::read_dir(directory).await {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return found,
        Err(error) => {
            tracing::warn!(%error, "a temporary directory could not be read");
            return found;
        }
    };
    loop {
        match listing.next_entry().await {
            Ok(Some(entry)) => {
                found.push((
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                ));
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, "a temporary directory could not be read to its end");
                break;
            }
        }
    }
    found
}

/// Removes a file or a directory that is left over, with what is in it. Returns whether
/// it was removed.
async fn remove_entry(path: &Path) -> bool {
    let removed = match fs::symlink_metadata(path).await {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path).await,
        Ok(_) => fs::remove_file(path).await,
        Err(error) => Err(error),
    };
    match removed {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!(%error, "a left-over temporary file could not be removed");
            false
        }
    }
}

/// What a purge of the trash came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrashPurged {
    /// The boards, blocks, and WebDAV nodes that went for good.
    pub records: u64,
    /// The files whose objects were doomed.
    pub files: usize,
    /// The workspaces that could not be removed, left for the next run.
    pub failed: usize,
}
