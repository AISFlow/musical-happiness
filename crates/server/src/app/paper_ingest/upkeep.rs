//! The recurring upkeep of the papers: a sweep of the queue every two seconds while the
//! server holds its lock, and, at the first sweep and hourly after it, a look for the
//! pages an older analyzer built, which reads the pages of every organization.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fvoci_store::Tenant;
use fvoci_store::paper::IngestJobKind;
use tokio_util::sync::CancellationToken;

use super::tend;
use crate::app::App;
use crate::error::AppError;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;

/// Interval between background extraction sweeps.
const UPKEEP_INTERVAL: Duration = Duration::from_secs(2);

/// How often a sweep, the first one included, looks for pages an older analyzer built.
const STALE_SCAN_INTERVAL: Duration = Duration::from_hours(1);

/// PDFs queued for reindexing per read of the stale scan, and the reads of one scan.
const STALE_BATCH: i64 = 200;
const MAX_STALE_BATCHES: usize = 50;

/// What the upkeep of the papers holds: the turn of one sweep at a time, whether the
/// sweeps of the papers and of the search's index are left to their `tend`, and whether
/// what the plans kept out was queued again with the plans off.
#[derive(Debug, Default)]
pub(crate) struct Upkeep {
    pub(super) turn: tokio::sync::Mutex<()>,
    by_hand: AtomicBool,
    pub(super) requeued_unbounded: AtomicBool,
}

impl App {
    /// Leaves the sweeps of the papers and of the search's index to their `tend` from
    /// here on ([`tend`], [`crate::search::tend`]): each calls the store every two
    /// seconds, which is in the way of a test that counts its calls.
    pub fn sweep_by_hand(&self) {
        self.inner
            .paper_upkeep
            .by_hand
            .store(true, Ordering::Relaxed);
    }

    /// Whether the sweeps are left to their `tend` ([`App::sweep_by_hand`]).
    pub(crate) fn sweeps_by_hand(&self) -> bool {
        self.inner.paper_upkeep.by_hand.load(Ordering::Relaxed)
    }
}

/// Starts the recurring paper-ingestion upkeep task (runs only while holding the server lock).
pub(crate) fn start_upkeep(app: App, stop: CancellationToken) -> RecurringTask {
    let mut next_stale_scan = Instant::now();
    RecurringTask::spawn("ingestPapers", UPKEEP_INTERVAL, move || {
        let (app, stop) = (app.clone(), stop.clone());
        let swept = !app.sweeps_by_hand();
        let scan_stale = swept && app.holds_server_lock() && Instant::now() >= next_stale_scan;
        if scan_stale {
            next_stale_scan = Instant::now() + STALE_SCAN_INTERVAL;
        }
        async move {
            if !swept || !app.holds_server_lock() {
                return;
            }
            let scanned = if scan_stale {
                queue_stale_reindex(&app).await
            } else {
                Ok(())
            };
            let outcome = match (scanned, tend(&app, &stop).await) {
                (Ok(()), Ok(_)) => JobOutcome::Done,
                (Err(error), _) | (_, Err(error)) => {
                    tracing::error!(%error, "paper ingest upkeep sweep failed");
                    JobOutcome::Failed
                }
            };
            app.metrics().job_ran(Job::IngestPapers, outcome);
        }
    })
}

/// Queues a reindex of every PDF whose pages an older analyzer built, a batch at a time
/// (each PDF queued is no longer stale to the next read).
async fn queue_stale_reindex(app: &App) -> Result<(), AppError> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the pages of every organization an older analyzer built"
    )]
    let everyone = app.housekeeping();
    for _ in 0..MAX_STALE_BATCHES {
        let stale = everyone
            .store()
            .find_stale_analyzer_nodes(fvoci_analyzer::ANALYZER_VERSION, STALE_BATCH)
            .await?;
        for node in &stale {
            let org = app.scoped(Tenant::org(&node.org_id)?);
            let (id, etag) = (&node.dav_node_id, &node.node_etag);
            org.store()
                .enqueue_library_ingest_job(id, etag, IngestJobKind::Reindex)
                .await?;
        }
        if i64::try_from(stale.len()).unwrap_or(i64::MAX) < STALE_BATCH {
            break;
        }
    }
    Ok(())
}
