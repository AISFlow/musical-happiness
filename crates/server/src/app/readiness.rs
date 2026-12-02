//! Whether the server is ready to serve: the database reads the table of the sessions,
//! and the file storage takes, gives back and removes a small file. Asked by the readiness check of the API and by a scrape of the metrics, and
//! kept for a few seconds, so that neither asks the database every time.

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

/// How long a caller that finds the answer stale waits for the one being made anew,
/// before it takes the stale one: a little more than a check may take.
const WAIT_FOR_ANSWER: Duration = Duration::from_millis(2500);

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
                if cached_epoch == epoch && at.elapsed() < S3_READY_FRESH_FOR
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

    /// The answer, made by `make` if there is none fresh (or if `s3_epoch` changed due
    /// to an operational S3 failure). Callers at the same moment share one making of it,
    /// in a task of its own. The first caller ever waits for it; a caller that finds the
    /// answer stale waits for the new one too, but not longer than [`WAIT_FOR_ANSWER`],
    /// after which it gets the stale one.
    async fn get<F>(&self, s3_epoch: Option<u64>, make: impl FnOnce() -> F) -> Readiness
    where
        F: Future<Output = Readiness> + Send + 'static,
    {
        match self.shared.last() {
            Some((at, readiness, epoch)) if at.elapsed() < FRESH_FOR && epoch == s3_epoch => {
                readiness
            }
            Some((_, stale, _)) => {
                if let Ok(making) = Arc::clone(&self.shared.making).try_lock_owned() {
                    let shared = Arc::clone(&self.shared);
                    let checks = make();
                    tokio::spawn(async move {
                        let _making = making;
                        shared.keep(checks.await, s3_epoch);
                    });
                    return match tokio::time::timeout(WAIT_FOR_ANSWER, self.shared.making.lock())
                        .await
                    {
                        Ok(_made) => self
                            .shared
                            .last()
                            .map_or(stale, |(_, readiness, _)| readiness),
                        Err(_) => stale,
                    };
                }
                // Another check is already running; wait for it, and re-run immediately if
                // its recorded S3 epoch predates an operational S3 error.
                match tokio::time::timeout(
                    WAIT_FOR_ANSWER,
                    Arc::clone(&self.shared.making).lock_owned(),
                )
                .await
                {
                    Ok(owned) => {
                        if let Some((at, readiness, epoch)) = self.shared.last()
                            && at.elapsed() < FRESH_FOR
                            && epoch == s3_epoch
                        {
                            return readiness;
                        }
                        let shared = Arc::clone(&self.shared);
                        let checks = make();
                        tokio::spawn(async move {
                            let _making = owned;
                            shared.keep(checks.await, s3_epoch);
                        });
                        match tokio::time::timeout(WAIT_FOR_ANSWER, self.shared.making.lock()).await
                        {
                            Ok(_made) => self
                                .shared
                                .last()
                                .map_or(stale, |(_, readiness, _)| readiness),
                            Err(_) => stale,
                        }
                    }
                    Err(_) => stale,
                }
            }
            None => {
                let _making = self.shared.making.lock().await;
                if let Some((at, readiness, epoch)) = self.shared.last()
                    && at.elapsed() < FRESH_FOR
                    && epoch == s3_epoch
                {
                    return readiness;
                }
                let readiness = make().await;
                self.shared.keep(readiness, s3_epoch);
                readiness
            }
        }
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
    /// Whether the server is ready, as the checks found it within the last five
    /// seconds (or 15 minutes for a healthy S3 bucket without operational errors), or
    /// made anew for this caller: the database and the file storage, side by side, two
    /// seconds each at most. See `Kept::get` for who waits.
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
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const READY: Readiness = Readiness {
        database: ReadinessCheck::Ok,
        files: ReadinessCheck::Ok,
    };
    const NOT_READY: Readiness = Readiness {
        database: ReadinessCheck::Failing,
        files: ReadinessCheck::Ok,
    };

    /// A maker of answers that counts how often it made one, and answers `answer`.
    fn maker(
        made: &Arc<AtomicU32>,
        answer: Readiness,
    ) -> impl FnOnce() -> std::future::Ready<Readiness> {
        let made = Arc::clone(made);
        move || {
            made.fetch_add(1, Ordering::SeqCst);
            std::future::ready(answer)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_is_kept_fresh_and_made_anew_once_when_stale() {
        let kept = Kept::default();
        let made = Arc::new(AtomicU32::new(0));
        assert_eq!(
            kept.get(None, maker(&made, READY)).await,
            READY,
            "the first waits"
        );
        assert_eq!(
            kept.get(None, maker(&made, NOT_READY)).await,
            READY,
            "fresh"
        );
        assert_eq!(made.load(Ordering::SeqCst), 1, "first check ran once");

        tokio::time::advance(FRESH_FOR).await;
        let (first, second) = tokio::join!(
            kept.get(None, maker(&made, NOT_READY)),
            kept.get(None, maker(&made, READY)),
        );
        assert_eq!(
            (first, second),
            (NOT_READY, NOT_READY),
            "stale: the new answer"
        );
        assert_eq!(made.load(Ordering::SeqCst), 2, "made anew once");
        assert_eq!(
            kept.get(None, maker(&made, READY)).await,
            NOT_READY,
            "fresh again"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_stale_answer_is_given_if_the_new_one_takes_too_long() {
        let kept = Kept::default();
        let made = Arc::new(AtomicU32::new(0));
        kept.get(None, maker(&made, READY)).await;
        tokio::time::advance(FRESH_FOR).await;
        let slow = || async {
            tokio::time::sleep(WAIT_FOR_ANSWER * 2).await;
            NOT_READY
        };
        assert_eq!(kept.get(None, slow).await, READY, "the stale one, in time");
    }

    #[tokio::test]
    async fn callers_of_the_first_answer_share_it() {
        let kept = Kept::default();
        let made = Arc::new(AtomicU32::new(0));
        let (first, second) = tokio::join!(
            kept.get(None, maker(&made, READY)),
            kept.get(None, maker(&made, NOT_READY)),
        );
        assert_eq!((first, second), (READY, READY), "both receive first result");
        assert_eq!(made.load(Ordering::SeqCst), 1, "only one check ran");
    }

    #[tokio::test(start_paused = true)]
    async fn s3_ok_is_cached_for_15_minutes_and_invalidated_immediately_on_error() {
        let kept = Arc::new(Kept::default());
        let db_checks = Arc::new(AtomicU32::new(0));
        let s3_probes = Arc::new(AtomicU32::new(0));
        let s3_healthy = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let run = |epoch: u64| {
            let kept = Arc::clone(&kept);
            let db_checks = Arc::clone(&db_checks);
            let s3_probes = Arc::clone(&s3_probes);
            let s3_healthy = Arc::clone(&s3_healthy);
            async move {
                let kept_for_make = Arc::clone(&kept);
                kept.get(Some(epoch), move || async move {
                    db_checks.fetch_add(1, Ordering::SeqCst);
                    let files = kept_for_make
                        .check_files_with(Some(epoch), move || async move {
                            s3_probes.fetch_add(1, Ordering::SeqCst);
                            if s3_healthy.load(Ordering::SeqCst) {
                                Ok::<(), &'static str>(())
                            } else {
                                Err("s3 outage")
                            }
                        })
                        .await;
                    Readiness {
                        database: ReadinessCheck::Ok,
                        files,
                    }
                })
                .await
            }
        };

        assert_eq!(run(0).await, READY, "initial check probes S3 once");
        assert_eq!(db_checks.load(Ordering::SeqCst), 1, "initial DB check");
        assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "initial S3 probe");

        // After 5s, DB is re-checked, while healthy S3 stays cached for 15 minutes.
        tokio::time::advance(FRESH_FOR).await;
        assert_eq!(run(0).await, READY, "healthy S3 cached across DB refresh");
        assert_eq!(db_checks.load(Ordering::SeqCst), 2, "DB re-checked at 5s");
        assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "S3 still cached at 5s");

        // Still cached just before 15 minutes (5s + 894s = 899s < 900s).
        tokio::time::advance(Duration::from_secs(894)).await;
        assert_eq!(run(0).await, READY, "healthy S3 still cached before 900s");
        assert_eq!(db_checks.load(Ordering::SeqCst), 3, "DB re-checked");
        assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "S3 still cached");

        // At 900s, S3 cache expires and re-probes once.
        tokio::time::advance(Duration::from_secs(6)).await;
        assert_eq!(run(0).await, READY, "S3 re-probed after 900s");
        assert_eq!(
            s3_probes.load(Ordering::SeqCst),
            2,
            "second S3 probe at 900s"
        );

        // Operational S3 error bumps epoch 0 -> 1: immediately invalidates even within 5s.
        s3_healthy.store(false, Ordering::SeqCst);
        let failed = run(1).await;
        assert_eq!(
            failed,
            Readiness {
                database: ReadinessCheck::Ok,
                files: ReadinessCheck::Failing,
            },
            "operational S3 error forces immediate re-probe"
        );
        assert_eq!(
            s3_probes.load(Ordering::SeqCst),
            3,
            "re-probed immediately on epoch bump"
        );

        // A failing S3 check is NOT cached for 15 minutes: recovers at the next 5s refresh.
        s3_healthy.store(true, Ordering::SeqCst);
        tokio::time::advance(FRESH_FOR).await;
        assert_eq!(run(1).await, READY, "recovers after 5s without waiting 15m");
        assert_eq!(
            s3_probes.load(Ordering::SeqCst),
            4,
            "re-probed after failing"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_check_that_does_not_answer_is_failing() {
        let check = checked("x", std::future::pending::<Result<(), String>>()).await;
        assert_eq!(check, ReadinessCheck::Failing);
    }

    #[test]
    fn the_refusal_names_the_failing_checks_in_fixed_words() {
        use ReadinessCheck::{Failing, Ok};
        let refusal = |database, files| Readiness { database, files }.refusal();
        assert_eq!(refusal(Ok, Ok), None);
        assert_eq!(refusal(Failing, Ok), Some("not ready: database"));
        assert_eq!(refusal(Ok, Failing), Some("not ready: files"));
        assert_eq!(
            refusal(Failing, Failing),
            Some("not ready: database, files")
        );
    }
}
