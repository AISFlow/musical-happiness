//! What the server runs besides its answers: the work that goes on after a response,
//! the places of the archives being made or read, and the numbers read for a scrape.

use tracing::Instrument as _;

use super::slots::Busy;
use super::{App, Claim, Slot};
use crate::error::{AppError, Reason};
use crate::metrics::{LaneWaiting, OpenUploads, Pool};

impl App {
    /// Runs `work` in the background, after the caller has returned. Used for
    /// notifications that must not delay or fail a request. The work goes on in the
    /// caller's span: what a request leaves behind (its mail, its notifications) logs
    /// with its `request_id`, after the line of its answer.
    pub fn spawn_background(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.inner
            .background
            .spawn(crate::scheduler::scope_background_upkeep(
                work.in_current_span(),
            ));
    }

    /// Runs `work` as a task of its own and returns its handle. Used to let a request
    /// handler finish what it started when its client goes away; shutdown waits for these
    /// tasks as it does for background work. The task goes on in the caller's span and
    /// request/upkeep task scope: what a request's handler logs or queries there is of its
    /// request (`request_log::log_request`), as every API handler runs in such a task.
    pub(crate) fn spawn_tracked<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        let work = work.in_current_span();
        if crate::scheduler::in_http_request() {
            self.inner
                .background
                .spawn(crate::scheduler::scope_http_request(work))
        } else if crate::scheduler::in_background_upkeep() {
            self.inner
                .background
                .spawn(crate::scheduler::scope_background_upkeep(work))
        } else {
            self.inner.background.spawn(work)
        }
    }

    /// Waits until all background work has finished, or `timeout` has passed. Returns
    /// `false` on timeout.
    pub async fn finish_background(&self, timeout: std::time::Duration) -> bool {
        self.inner.background.close();
        let finished = tokio::time::timeout(timeout, self.inner.background.wait())
            .await
            .is_ok();
        self.inner.background.reopen();
        finished
    }

    /// Takes the place of an export of the user's, given back when the [`Slot`] is
    /// dropped.
    ///
    /// # Errors
    ///
    /// Returns a 429 if the user has an export running (reason `export_running`) or the
    /// server runs as many as `max_concurrent_exports` (reason `server_exports_busy`).
    pub fn start_export(&self, user_id: &str) -> Result<Slot, AppError> {
        self.inner.exports.take(user_id).map_err(|busy| match busy {
            Busy::User => AppError::limited(
                "an export of yours is running; try again when it is done",
                Reason::ExportRunning,
            ),
            Busy::Server => AppError::limited(
                "the server runs as many exports as it may; try again later",
                Reason::ServerExportsBusy,
            ),
        })
    }

    /// How many exports and how many imports hold their place, as their limits count
    /// them: for the metrics.
    fn archives_running(&self) -> (usize, usize) {
        (self.inner.exports.held(), self.inner.imports.held())
    }

    /// Reads into the metrics what is measured by asking, for a scrape: the archives
    /// that hold their place, the connection pool, the open uploads and the live
    /// sessions. The last two stay as they were if the database cannot be read in time,
    /// which is counted, or another scrape is reading them.
    pub(crate) async fn read_storage_metrics(&self) {
        let metrics = self.metrics();
        if !metrics.is_kept() {
            return;
        }
        let (exports, imports) = self.archives_running();
        metrics.set_archives_running(exports, imports);
        let pool = self.store().pool_status();
        metrics.set_pool(Pool {
            connections: pool.connections,
            idle: pool.idle,
            max_connections: pool.max_connections,
        });
        let now = crate::auth::now_millis();
        let store = self.store().clone();
        let open_uploads = async move {
            let open = store.open_uploads(now).await?;
            Ok::<_, fvoci_store::StoreError>(OpenUploads {
                sessions: open.sessions,
                bytes: open.bytes,
            })
        };
        let idle_since = now.saturating_sub(self.config().session_idle_millis());
        let store = self.store().clone();
        let live_sessions = async move { store.count_live_sessions(now, idle_since).await };
        let store = self.store().clone();
        let outbox = async move {
            let depths = store.mail_outbox_depth(now).await?;
            // Every lane, one none waits in at zero.
            Ok::<_, fvoci_store::StoreError>(
                fvoci_model::MailLane::ALL
                    .into_iter()
                    .map(|lane| {
                        let depth = depths.iter().find(|depth| depth.lane == lane);
                        LaneWaiting {
                            lane: lane.as_str(),
                            waiting: depth.map_or(0, |depth| depth.waiting),
                            oldest_due_seconds: depth
                                .and_then(|depth| depth.oldest_due)
                                .map_or(0, |due| now.saturating_sub(due).max(0) / 1000),
                        }
                    })
                    .collect(),
            )
        };
        tokio::join!(
            metrics.read_open_uploads(open_uploads),
            metrics.read_live_sessions(live_sessions),
            metrics.read_mail_outbox(outbox),
        );
    }

    /// Takes the place of an import of the user's, as [`Self::start_export`] does.
    ///
    /// # Errors
    ///
    /// Returns a 429 if the user has an import running (reason `import_running`) or the
    /// server runs as many as `max_concurrent_imports` (reason `server_imports_busy`).
    pub fn start_import(&self, user_id: &str) -> Result<Slot, AppError> {
        self.inner.imports.take(user_id).map_err(import_busy)
    }

    /// Claims the place of an import of the user's whose file is still to arrive: it
    /// takes one of the server's places once the file is there (`start_claimed`).
    ///
    /// # Errors
    ///
    /// Returns a 429 if the user has an import running (reason `import_running`).
    pub fn claim_import(&self, user_id: &str) -> Result<Claim, AppError> {
        self.inner.imports.claim(user_id).map_err(import_busy)
    }
}

/// The place on the server of the import `claim` was claimed for.
///
/// # Errors
///
/// Returns a 429 if the server runs as many imports as `max_concurrent_imports`
/// (reason `server_imports_busy`).
pub(crate) fn start_claimed(claim: Claim) -> Result<Slot, AppError> {
    claim.start().map_err(import_busy)
}

/// How long a client is asked to wait before it sends an import the server had no room
/// for again, in seconds: an import holds its place for seconds to minutes, and the
/// client waits longer each time it is refused (`apps/web/src/lib/api/import-room.ts`).
const IMPORTS_BUSY_RETRY_AFTER_SECONDS: u64 = 10;

/// The 429 of an import refused for `busy`, with its reason.
fn import_busy(busy: Busy) -> AppError {
    match busy {
        Busy::User => AppError::limited(
            "an import of yours is running; try again when it is done",
            Reason::ImportRunning,
        ),
        Busy::Server => AppError::imports_busy(IMPORTS_BUSY_RETRY_AFTER_SECONDS),
    }
}

#[cfg(test)]
mod tests {
    use super::{Busy, IMPORTS_BUSY_RETRY_AFTER_SECONDS, import_busy};

    /// The server's own lack of room tells the client when to send the import again
    /// (`retryAfter`, and the `Retry-After` the answer is given from it), so that it can
    /// do so while its reader sees it importing; the reader's own import running asks for
    /// no wait, since only its end frees the place.
    #[test]
    fn an_import_the_server_has_no_room_for_says_when_to_send_it_again() {
        let server = import_busy(Busy::Server).body();
        assert_eq!(server.status, 429);
        assert_eq!(server.reason.as_deref(), Some("server_imports_busy"));
        assert_eq!(server.retry_after, Some(IMPORTS_BUSY_RETRY_AFTER_SECONDS));

        let user = import_busy(Busy::User).body();
        assert_eq!(user.status, 429);
        assert_eq!(user.reason.as_deref(), Some("import_running"));
        assert_eq!(user.retry_after, None);
    }
}
