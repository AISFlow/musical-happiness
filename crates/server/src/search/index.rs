//! The index job: analyzes the rows of the search that a write left stale (past its
//! transaction's budget, see `fvoci_store::search_index`) or that an older analyzer
//! made, and the files whose name or text changed. Every [`INTERVAL`], on the server
//! that holds the lock, a few batches of each, taken with `FOR UPDATE SKIP LOCKED`.

use std::time::Duration;

use crate::app::App;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;

/// How often the job runs.
const INTERVAL: Duration = Duration::from_secs(2);

/// The most batches of blocks, and of files, one run analyzes: what is left waits for
/// the next run.
const BATCHES_A_RUN: usize = 16;

/// Analyzes what is stale, up to [`BATCHES_A_RUN`] batches of blocks and of files, and
/// says how many rows it analyzed. Counted as a run of the job `index_search`: failed if
/// a batch could not be read or written (it is taken again by the next run). The
/// server does it by itself while it holds the lock; this is for its tests too.
pub async fn tend(app: &App) -> usize {
    #[expect(
        clippy::disallowed_methods,
        reason = "the stale rows of the search of every organization"
    )]
    let everyone = app.housekeeping();
    let store = everyone.store();
    let mut analyzed = 0;
    let mut outcome = JobOutcome::Done;
    for drain in [Drain::Blocks, Drain::Files] {
        for _ in 0..BATCHES_A_RUN {
            let batch = match drain {
                Drain::Blocks => store.index_stale_blocks().await,
                Drain::Files => store.index_stale_files().await,
            };
            match batch {
                Ok(0) => break,
                Ok(rows) => analyzed += rows,
                Err(error) => {
                    tracing::error!(%error, what = drain.said(), "the search could not be indexed");
                    outcome = JobOutcome::Failed;
                    break;
                }
            }
        }
    }
    app.metrics().job_ran(Job::IndexSearch, outcome);
    analyzed
}

/// What a batch of the job analyzes.
#[derive(Debug, Clone, Copy)]
enum Drain {
    Blocks,
    Files,
}

impl Drain {
    const fn said(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::Files => "files",
        }
    }
}

/// Starts the index job ([`tend`]), which works only while this server holds the lock
/// and its sweeps are not left to [`tend`] ([`App::sweep_by_hand`]).
pub(crate) fn start_upkeep(app: &App) -> RecurringTask {
    let app = app.clone();
    RecurringTask::spawn_starting_now("indexSearch", INTERVAL, move || {
        let app = app.clone();
        async move {
            if app.holds_server_lock() && !app.sweeps_by_hand() {
                tend(&app).await;
            }
        }
    })
}
