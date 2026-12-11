//! The index job: analyzes the rows of the search that a write left stale (past its
//! transaction's budget, see `fvoci_store::search_index`) or that an older analyzer
//! made, and the files whose name or text changed. Every [`INTERVAL`], on the server
//! that holds the lock, a few batches, each of one organization's rows of one kind.
//!
//! The organizations are taken in turn: a batch of each whose rows are stale, then the
//! next of each that has more, a run starting after the organization the last one
//! ended with, so that no organization's backlog keeps another's rows waiting. A row
//! whose write fails is left alone for a while, longer each time it fails again, and
//! the rows after it go on ([`Turns`]).

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use fvoci_store::search_index::{Indexed, StaleGroup};
use tokio::time::Instant;

use crate::app::App;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;

/// How often the job runs.
const INTERVAL: Duration = Duration::from_secs(2);

/// The most batches one run analyzes: what is left waits for the next run.
const BATCHES_A_RUN: usize = 16;

/// How long a row whose write failed is left alone the first time; twice as long with
/// every failure after, up to [`LONGEST_LEAVE`].
const FIRST_LEAVE: Duration = Duration::from_secs(30);
/// See [`FIRST_LEAVE`].
const LONGEST_LEAVE: Duration = Duration::from_hours(1);
/// The most rows the job remembers it leaves alone: past them it forgets those whose
/// time is up first.
const MOST_LEFT: usize = 10_000;

/// What the job keeps from one run to the next: whose rows the last batch was of, and
/// the rows it leaves alone.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    last: Option<String>,
    left: HashMap<(Indexed, String), Left>,
}

/// A row left alone: until when, and how many times its write failed in a row.
#[derive(Debug, Clone, Copy)]
struct Left {
    until: Instant,
    failures: u32,
}

impl Turns {
    /// `groups` in the order a run takes them: those of the organizations after the
    /// one the last batch was of, then the others, each organization's together.
    fn order(&self, mut groups: Vec<StaleGroup>) -> VecDeque<StaleGroup> {
        groups.sort();
        let first = self.last.as_ref().map_or(0, |last| {
            groups.partition_point(|group| group.org_id <= *last)
        });
        groups.rotate_left(first);
        groups.into()
    }

    /// The rows of `indexed` left alone at `now`.
    fn leaving(&self, indexed: Indexed, now: Instant) -> Vec<String> {
        self.left
            .iter()
            .filter(|((of, _), left)| *of == indexed && left.until > now)
            .map(|((_, id), _)| id.clone())
            .collect()
    }

    /// Leaves the row `id` of `indexed`, whose write failed at `now`, alone for a while.
    fn failed(&mut self, indexed: Indexed, id: String, now: Instant) {
        if self.left.len() >= MOST_LEFT {
            let first_up = self.left.iter().min_by_key(|(_, left)| left.until);
            if let Some(key) = first_up.map(|(key, _)| key.clone()) {
                self.left.remove(&key);
            }
        }
        let left = self.left.entry((indexed, id)).or_insert(Left {
            until: now,
            failures: 0,
        });
        let leave = FIRST_LEAVE
            .saturating_mul(2_u32.saturating_pow(left.failures))
            .min(LONGEST_LEAVE);
        left.until = now + leave;
        left.failures = left.failures.saturating_add(1);
    }

    /// Forgets the rows whose time is up long enough that they no longer fail in a row.
    fn forget_past(&mut self, now: Instant) {
        self.left.retain(|_, left| left.until + LONGEST_LEAVE > now);
    }
}

/// Analyzes what is stale, up to `BATCHES_A_RUN` batches taken in turn as the module
/// says, and says how many rows it analyzed. Counted as a run of the job
/// `index_search`: failed if the stale rows could not be read, or a row could not be
/// written (that row is left alone for a while). The server does it by itself while it
/// holds the lock; this is for its tests too.
pub async fn tend(app: &App) -> usize {
    #[expect(
        clippy::disallowed_methods,
        reason = "the stale rows of the search of every organization"
    )]
    let everyone = app.housekeeping();
    let store = everyone.store();
    let mut outcome = JobOutcome::Done;
    let mut queue = match store.stale_search_groups().await {
        Ok(groups) => app.search().turns(|turns| {
            turns.forget_past(Instant::now());
            turns.order(groups)
        }),
        Err(error) => {
            tracing::error!(%error, "the stale rows of the search could not be read");
            app.metrics().job_ran(Job::IndexSearch, JobOutcome::Failed);
            return 0;
        }
    };
    let mut analyzed = 0;
    for _ in 0..BATCHES_A_RUN {
        let Some(group) = queue.pop_front() else {
            break;
        };
        let leaving = app
            .search()
            .turns(|turns| turns.leaving(group.indexed, Instant::now()));
        let leaving: Vec<&str> = leaving.iter().map(String::as_str).collect();
        let batch = match store.index_stale(&group, &leaving).await {
            Ok(batch) => batch,
            Err(error) => {
                tracing::error!(%error, org_id = %group.org_id, "the search could not be indexed");
                outcome = JobOutcome::Failed;
                continue;
            }
        };
        analyzed += batch.analyzed;
        let more = batch.analyzed > 0 || !batch.failed.is_empty();
        app.search().turns(|turns| {
            for (id, error) in batch.failed {
                tracing::error!(
                    %error,
                    org_id = %group.org_id,
                    %id,
                    "a row of the search could not be indexed; left alone for a while"
                );
                outcome = JobOutcome::Failed;
                turns.failed(group.indexed, id, Instant::now());
            }
            turns.last = Some(group.org_id.clone());
        });
        // A batch that took rows may have left more; one that only met rows a write
        // held waits for the next run.
        if more {
            queue.push_back(group);
        }
    }
    app.metrics().job_ran(Job::IndexSearch, outcome);
    analyzed
}

/// Starts the index job ([`tend`]), which works only while this server holds the lock
/// and its sweeps are not left to [`tend`] ([`App::sweep_by_hand`]); and with it, at
/// each of its runs, a run of the embedding job in the background, unless one is under
/// way (`super::embed`).
pub(crate) fn start_upkeep(app: &App) -> RecurringTask {
    let app = app.clone();
    RecurringTask::spawn_starting_now("indexSearch", INTERVAL, move || {
        let app = app.clone();
        async move {
            if app.holds_server_lock() && !app.sweeps_by_hand() {
                tend(&app).await;
                super::embed::start_run(&app);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(org_id: &str, indexed: Indexed) -> StaleGroup {
        StaleGroup {
            org_id: org_id.to_owned(),
            indexed,
            version: 0,
        }
    }

    #[test]
    fn a_run_starts_after_the_organization_the_last_ended_with() {
        let groups = || {
            vec![
                group("c", Indexed::Blocks),
                group("a", Indexed::Files),
                group("b", Indexed::Blocks),
                group("a", Indexed::Blocks),
            ]
        };
        let orgs = |turns: &Turns| -> Vec<String> {
            turns
                .order(groups())
                .into_iter()
                .map(|group| group.org_id)
                .collect()
        };
        let mut turns = Turns::default();
        assert_eq!(orgs(&turns), ["a", "a", "b", "c"]);
        turns.last = Some("a".to_owned());
        assert_eq!(orgs(&turns), ["b", "c", "a", "a"]);
        turns.last = Some("c".to_owned());
        assert_eq!(
            orgs(&turns),
            ["a", "a", "b", "c"],
            "after the last, the first"
        );
    }

    #[test]
    fn a_row_that_fails_is_left_alone_longer_each_time() {
        let mut turns = Turns::default();
        let now = Instant::now();
        turns.failed(Indexed::Files, "f".to_owned(), now);
        assert_eq!(turns.leaving(Indexed::Files, now), ["f"]);
        assert!(
            turns.leaving(Indexed::Blocks, now).is_empty(),
            "of its kind"
        );
        assert_eq!(
            turns.leaving(Indexed::Files, now + FIRST_LEAVE),
            Vec::<String>::new()
        );
        turns.failed(Indexed::Files, "f".to_owned(), now + FIRST_LEAVE);
        let again = now + FIRST_LEAVE;
        assert_eq!(turns.leaving(Indexed::Files, again + FIRST_LEAVE), ["f"]);
        assert_eq!(
            turns.leaving(Indexed::Files, again + FIRST_LEAVE * 2),
            Vec::<String>::new()
        );
        for _ in 0..40 {
            turns.failed(Indexed::Files, "f".to_owned(), now);
        }
        assert!(
            turns
                .leaving(Indexed::Files, now + LONGEST_LEAVE)
                .is_empty(),
            "never longer"
        );
        turns.forget_past(now + LONGEST_LEAVE * 3);
        assert!(turns.left.is_empty(), "forgotten once long past");
    }
}
