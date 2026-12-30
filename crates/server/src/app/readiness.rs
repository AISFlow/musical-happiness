//! Whether the server is ready to serve: the database reads the table of the sessions,
//! and the file storage takes, gives back and removes a small file. Asked by the
//! readiness check of the API and by a scrape of the metrics, and kept for a few seconds,
//! so that neither asks the database every time.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::time::Instant;

use super::App;
use crate::metrics::ReadyCheck;

/// How long an answer of the database and local-disk checks stays fresh.
const FRESH_FOR: Duration = Duration::from_secs(5);

/// How long a successful S3 `.fvoci-ready` round-trip stays cached when no operational
/// S3 error has occurred (15 minutes).
const S3_READY_FRESH_FOR: Duration = Duration::from_mins(15);

/// How long one check may take before it counts as failing.
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a caller that finds the answer stale waits in all for the one being made
/// anew, before it takes the stale one: a little more than a check may take.
const WAIT_FOR_ANSWER: Duration = Duration::from_millis(2500);

// A request of the object store unanswered for twice a check's time is taken for a
// failure ([`crate::storage::UNANSWERED_FOR`]): a check of its own would have failed.
const _: () = assert!(
    crate::storage::UNANSWERED_FOR.as_millis() == 2 * CHECK_TIMEOUT.as_millis(),
    "an object store request unanswered for two checks' time counts as a failure"
);

/// How one check came out. Its words are the whole answer: no cause of a failure
/// leaves the server, the log has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessCheck {
    /// It answered in time.
    Ok,
    /// It failed or did not answer in two seconds.
    Failing,
}

/// The checks of the readiness: what the server depends on to serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Readiness {
    /// Whether the database reads the table of the sessions (it answers, and has not
    /// lost a table every signed-in request reads), and this process holds the lock of
    /// the server of the database in it.
    pub database: ReadinessCheck,
    /// Whether the file storage can be used: a small file is written to it, read back and
    /// removed, on the local disk as on the object store.
    pub files: ReadinessCheck,
}

impl Readiness {
    /// Why the server is not ready, in fixed words that name the failing checks; `None`
    /// if it is ready.
    pub fn refusal(&self) -> Option<&'static str> {
        use ReadinessCheck::{Failing, Ok};
        match (self.database, self.files) {
            (Ok, Ok) => None,
            (Failing, Ok) => Some("not ready: database"),
            (Ok, Failing) => Some("not ready: files"),
            (Failing, Failing) => Some("not ready: database, files"),
        }
    }
}

/// The last answer of the checks, and the turns of making it.
#[derive(Debug)]
pub(super) struct Kept {
    shared: Arc<Shared>,
    /// Held while the file storage is checked, also past the check's timeout: a check
    /// that hangs (a mount that does not answer) holds a thread, and the next is not
    /// started beside it but counted as failing.
    files_turn: Arc<tokio::sync::Semaphore>,
    /// Last successful S3 `.fvoci-ready` round-trip and the S3 failure epoch observed
    /// before that probe ran. Cleared on any probe failure and bypassed immediately if
    /// an operational S3 error increments the failure epoch.
    s3_ok: Mutex<Option<(Instant, u64)>>,
}

/// What the task that makes the answer anew shares with the callers.
#[derive(Debug, Default)]
struct Shared {
    /// The last answer, when it was made, and the S3 failure epoch observed before it ran.
    answer: Mutex<Option<(Instant, Readiness, Option<u64>)>>,
    /// Held while the answer is made: one at a time.
    making: Arc<tokio::sync::Mutex<()>>,
}

impl Shared {
    fn keep(&self, readiness: Readiness, s3_epoch: Option<u64>) {
        *self.answer.lock().expect("lock poisoned") = Some((Instant::now(), readiness, s3_epoch));
    }

    fn last(&self) -> Option<(Instant, Readiness, Option<u64>)> {
        *self.answer.lock().expect("lock poisoned")
    }

    /// The last answer, if it stands for a caller who read the S3 failure epoch `epoch`
    /// ([`stands`]).
    fn standing(&self, epoch: Option<u64>) -> Option<Readiness> {
        self.last()
            .filter(|&(at, readiness, made_at)| stands(at, readiness, made_at, epoch))
            .map(|(_, readiness, _)| readiness)
    }

    /// The last answer, or `stale` if there is none.
    fn last_or(&self, stale: Readiness) -> Readiness {
        self.last().map_or(stale, |(_, readiness, _)| readiness)
    }
}

/// Whether an answer made at `at`, after the S3 failure epoch read `made_at`, stands
/// for a caller who read `epoch`: it is younger than [`FRESH_FOR`], and either no S3
/// request failed since it was begun, or it says already that the files fail (a failure
/// since makes it no truer, and making it anew at every failure would only load the
/// database and the bucket while they fail).
fn stands(at: Instant, readiness: Readiness, made_at: Option<u64>, epoch: Option<u64>) -> bool {
    at.elapsed() < FRESH_FOR
        && (readiness.files == ReadinessCheck::Failing || no_failure_since(made_at, epoch))
}

/// Whether no S3 request failed after the epoch `made_at` was read, as of `epoch`: the
/// epoch only grows, and one read later may be the larger. Without S3 there is none.
fn no_failure_since(made_at: Option<u64>, epoch: Option<u64>) -> bool {
    epoch.is_none_or(|epoch| made_at.is_some_and(|made_at| made_at >= epoch))
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            shared: Arc::default(),
            files_turn: Arc::new(tokio::sync::Semaphore::new(1)),
            s3_ok: Mutex::new(None),
        }
    }
}

impl Kept {
    /// Whether the cached S3 `Ok` check is still within [`S3_READY_FRESH_FOR`] and no
    /// operational S3 error has incremented `epoch` since it was recorded.
    fn s3_ok_is_fresh(&self, epoch: u64) -> bool {
        matches!(
            *self.s3_ok.lock().expect("lock poisoned"),
            Some((at, cached_epoch))
                if cached_epoch >= epoch && at.elapsed() < S3_READY_FRESH_FOR
        )
    }

    /// Records a successful S3 readiness probe for the `epoch` observed before it ran.
    fn keep_s3_ok(&self, epoch: u64) {
        *self.s3_ok.lock().expect("lock poisoned") = Some((Instant::now(), epoch));
    }

    /// Drops any cached S3 `Ok` result so the next check re-probes the bucket.
    fn clear_s3_ok(&self) {
        *self.s3_ok.lock().expect("lock poisoned") = None;
    }

    /// The answer, made by `make` if none stands ([`stands`]). Callers at the same
    /// moment share one making of it, in a task of its own. The first caller ever waits
    /// for it; a caller that finds no standing answer waits for a new one too, but not
    /// longer than [`WAIT_FOR_ANSWER`] in all, after which it gets the last one.
    async fn get<F>(&self, s3_epoch: Option<u64>, make: impl FnOnce() -> F) -> Readiness
    where
        F: Future<Output = Readiness> + Send + 'static,
    {
        if let Some(readiness) = self.shared.standing(s3_epoch) {
            return readiness;
        }
        let Some((_, stale, _)) = self.shared.last() else {
            return self.first(s3_epoch, make).await;
        };
        let deadline = Instant::now() + WAIT_FOR_ANSWER;
        // The turn to make the answer: at once, or after the making under way, whose
        // answer may stand for this caller too.
        let making = if let Ok(making) = Arc::clone(&self.shared.making).try_lock_owned() {
            making
        } else {
            let waited = Arc::clone(&self.shared.making).lock_owned();
            let Ok(making) = tokio::time::timeout_at(deadline, waited).await else {
                return self.shared.last_or(stale);
            };
            if let Some(readiness) = self.shared.standing(s3_epoch) {
                return readiness;
            }
            making
        };
        let shared = Arc::clone(&self.shared);
        let checks = make();
        crate::scheduler::spawn_inheriting_scope(async move {
            let _making = making;
            shared.keep(checks.await, s3_epoch);
        });
        // The lock is fair: it comes once the making just begun has kept its answer, or
        // the time is up and the last answer is given.
        let _made = tokio::time::timeout_at(deadline, self.shared.making.lock()).await;
        self.shared.last_or(stale)
    }

    /// The first answer ever, which every caller waits for: there is none to give
    /// instead.
    async fn first<F>(&self, s3_epoch: Option<u64>, make: impl FnOnce() -> F) -> Readiness
    where
        F: Future<Output = Readiness> + Send + 'static,
    {
        let _making = self.shared.making.lock().await;
        if let Some(readiness) = self.shared.standing(s3_epoch) {
            return readiness;
        }
        let readiness = make().await;
        self.shared.keep(readiness, s3_epoch);
        readiness
    }

    /// Runs `probe` for the file storage in a task of its own, honoring the 15-minute S3
    /// `Ok` cache when `s3_epoch` is `Some` and matches the cached epoch.
    async fn check_files_with<F, E>(
        &self,
        s3_epoch: Option<u64>,
        probe: impl FnOnce() -> F,
    ) -> ReadinessCheck
    where
        F: Future<Output = Result<(), E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        if let Some(epoch) = s3_epoch
            && self.s3_ok_is_fresh(epoch)
        {
            return ReadinessCheck::Ok;
        }
        let Ok(turn) = Arc::clone(&self.files_turn).try_acquire_owned() else {
            tracing::warn!(
                check = "files",
                "the last check of the file storage has not ended"
            );
            if s3_epoch.is_some() {
                self.clear_s3_ok();
            }
            return ReadinessCheck::Failing;
        };
        let work = probe();
        let check = tokio::spawn(async move {
            let _turn = turn;
            work.await
        });
        let outcome = checked("files", async move {
            check
                .await
                .map_err(|error| format!("the check did not end: {error}"))?
                .map_err(|error| error.to_string())
        })
        .await;
        if let Some(epoch) = s3_epoch {
            match outcome {
                ReadinessCheck::Ok => self.keep_s3_ok(epoch),
                ReadinessCheck::Failing => self.clear_s3_ok(),
            }
        }
        outcome
    }
}

impl App {
    /// Whether the server is ready: the answer of the checks kept from the last five
    /// seconds if it stands, or made anew for this caller, the database and the file
    /// storage side by side, two seconds each at most. A passing probe of an S3 bucket
    /// is kept 15 minutes, as long as no request of the bucket fails or goes unanswered
    /// for four seconds (`storage::UNANSWERED_FOR`). See `Kept::get` for who waits.
    pub async fn readiness(&self) -> Readiness {
        let s3_epoch = self.files().s3_failure_epoch();
        let app = self.clone();
        self.inner
            .readiness
            .get(s3_epoch, move || async move {
                app.check_readiness(s3_epoch).await
            })
            .await
    }

    /// Makes the checks, and sets the gauges of the metrics from them. The database's
    /// check is one call of the store, measured as any other.
    async fn check_readiness(&self, s3_epoch: Option<u64>) -> Readiness {
        let (database, files) = tokio::join!(
            checked("database", self.check_ready_as_the_server()),
            self.check_files(s3_epoch),
        );
        let readiness = Readiness { database, files };
        self.metrics().set_ready([
            (
                ReadyCheck::Database,
                readiness.database == ReadinessCheck::Ok,
            ),
            (ReadyCheck::Files, readiness.files == ReadinessCheck::Ok),
        ]);
        readiness
    }

    /// Checks the file storage in a task of its own that holds the turn of the files
    /// until the check ends, whether or not it ended in time.
    async fn check_files(&self, s3_epoch: Option<u64>) -> ReadinessCheck {
        let files = self.files().clone();
        self.inner
            .readiness
            .check_files_with(s3_epoch, move || async move { files.check().await })
            .await
    }
}

/// How the check `name` that is `work` came out; a failure is logged with its cause.
async fn checked<E: std::fmt::Display>(
    name: &'static str,
    work: impl Future<Output = Result<(), E>>,
) -> ReadinessCheck {
    match tokio::time::timeout(CHECK_TIMEOUT, work).await {
        Ok(Ok(())) => ReadinessCheck::Ok,
        Ok(Err(error)) => {
            tracing::warn!(check = name, %error, "a readiness check failed");
            ReadinessCheck::Failing
        }
        Err(_) => {
            tracing::warn!(check = name, "a readiness check did not answer in time");
            ReadinessCheck::Failing
        }
    }
}

#[cfg(test)]
mod tests;
