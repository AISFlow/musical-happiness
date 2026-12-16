//! The embedding job: every run, on the server that holds the lock, a turn of each of a
//! few organizations that have something to do, the one served the longest ago first
//! (`Store::embedding_orgs_due`), however much another owes. One run at a time: the
//! index lane makes one call at a time.
//!
//! A turn resolves the organization's route again ([`super::route`]) and makes its model
//! the active one if it is not; deletes a batch of a former model's vectors; queues a
//! batch of its text again after a change of model; and embeds up to
//! [`SOURCES_A_TURN`] owed sources, their chunks sent a few at a time (`super::batch`), all by
//! [`TURN_TIME`]. The organization is noted served before its turn begins, and the turn
//! runs as a task of its own: a turn that fails, or panics, lets the others go first
//! next, and the sources it took are owed again once their lease is up, their take
//! counted. A turn asks the organization's route again before each call it makes, and
//! stops where it changed (`super::batch`).
//!
//! An organization with nothing owed is resolved again all the same, a few a run, the
//! one resolved the longest ago first: once after the server starts (its own lanes may
//! be new), every [`RESOLVE_EVERY`] after, and at the next run after its plan is written
//! (the schema forgets when it was resolved). A model of the same name over another
//! endpoint is another model: its settings' change takes the active one away, and every
//! vector of before goes before a model is active again.
//!
//! What fails of a source's text (a vector that is not a number, or has no direction,
//! or a refusal of it: see `super::batch`) is recorded on it, owed again later each time ([`FIRST_RETRY`], doubling to
//! [`LONGEST_RETRY`]) and given up past [`MOST_ATTEMPTS`]: the dead letter. What fails of
//! the provider (a status, the network, its time, a refused address, an answer that is
//! not its vectors) gives the sources back uncounted and leaves the organization alone,
//! longer each time in a row. Organizations never resolved are resolved first, a few a
//! run (`Store::embedding_orgs_to_resolve`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_model::search::embedding::ModelId;
use fvoci_store::embeddings::{TakenJob, Written};
use tracing::Instrument as _;

use super::batch::{Embedded, Still, embed_jobs, overrun};
use super::call::{Failure, Target};
use super::{Embedder, Route, RunHeld};
use crate::app::App;
use crate::error::AppError;
use crate::metrics::{Job, JobOutcome};

/// How many organizations one run serves.
const ORGS_A_RUN: i64 = 8;
/// How many organizations one run resolves again, besides those it serves.
const RESOLVES_A_RUN: i64 = 32;
/// How long an organization's route stands before the job resolves it again.
pub(crate) const RESOLVE_EVERY: Duration = Duration::from_mins(15);
/// How many owed sources one turn embeds.
pub(crate) const SOURCES_A_TURN: i64 = 8;
/// How many vectors of a former model one turn deletes, of each kind.
const PURGE_BATCH: i64 = 1_000;
/// How many sources one turn queues again after a change of model.
const BACKFILL_BATCH: i64 = 1_000;
/// How long a turn may embed: past it, what is left is given back for the next.
pub(crate) const TURN_TIME: Duration = Duration::from_secs(90);
/// How long a taken source is held past the longest a turn may take (its time, and a
/// source begun going on past it: `super::batch::overrun`).
const LEASE_PAST_TURN: Duration = Duration::from_secs(30);
/// How long a source whose text failed waits the first time.
pub(crate) const FIRST_RETRY: Duration = Duration::from_secs(30);
/// See [`FIRST_RETRY`].
pub(crate) const LONGEST_RETRY: Duration = Duration::from_hours(1);
/// How many takes of a source fail before it is given up.
pub(crate) const MOST_ATTEMPTS: i64 = 8;
/// The most organizations whose failures in a row are kept.
const MOST_PAUSES_KEPT: usize = 10_000;

/// What a run did, for its tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EmbedRun {
    /// The organizations it served.
    pub orgs: usize,
    /// The sources whose vectors it wrote.
    pub written: usize,
    /// The sources whose text failed, recorded.
    pub failed: usize,
    /// The sources given back unembedded: their provider failed, or the turn's time was
    /// up.
    pub released: usize,
}

impl EmbedRun {
    fn add(&mut self, turn: Self) {
        self.orgs += turn.orgs;
        self.written += turn.written;
        self.failed += turn.failed;
        self.released += turn.released;
    }
}

/// The wait of a source whose text failed for the `attempts`th time: `None` past
/// [`MOST_ATTEMPTS`].
pub(crate) fn retry_after(attempts: i64) -> Option<Duration> {
    if attempts >= MOST_ATTEMPTS {
        return None;
    }
    let doubled = u32::try_from(attempts.saturating_sub(1).max(0)).unwrap_or(u32::MAX);
    Some(
        FIRST_RETRY
            .saturating_mul(2_u32.saturating_pow(doubled))
            .min(LONGEST_RETRY),
    )
}

impl Embedder {
    /// How long `org_id` is left alone after its provider failed again: [`FIRST_RETRY`],
    /// doubling with each failure in a row up to [`LONGEST_RETRY`].
    fn pause_for(&self, org_id: &str) -> Duration {
        let mut pauses = self
            .pauses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pauses.len() >= MOST_PAUSES_KEPT && !pauses.contains_key(org_id) {
            pauses.clear();
        }
        let failures = pauses.entry(org_id.to_owned()).or_insert(0);
        let pause = FIRST_RETRY
            .saturating_mul(2_u32.saturating_pow(*failures))
            .min(LONGEST_RETRY);
        *failures = failures.saturating_add(1);
        pause
    }

    /// Before when a route stored is resolved again at `now`: before this server's
    /// first run, or [`RESOLVE_EVERY`] before `now`, whichever is later.
    fn resolved_before(&self, now: i64) -> i64 {
        let first = *self.first_run.get_or_init(|| now);
        first.max(now.saturating_sub(millis(RESOLVE_EVERY)))
    }

    /// `org_id`'s provider answered: its next failure is the first in a row.
    fn served(&self, org_id: &str) {
        self.pauses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(org_id);
    }
}

/// Starts a run of the job in the background, unless one is under way.
pub(crate) fn start_run(app: &App) {
    let Some(held) = app.search().embedder().take_run() else {
        return;
    };
    let running = app.clone();
    app.spawn_background(async move {
        run(&running, held).await;
    });
}

/// Runs the job once, as the module says, unless a run is under way (then it does
/// nothing), and says what it did. Counted as a run of the job `embed_text`: failed if
/// the organizations could not be read, or a turn failed. The server runs it by itself
/// while it holds the lock; this is for its tests too.
pub async fn tend_embeddings(app: &App) -> EmbedRun {
    let Some(held) = app.search().embedder().take_run() else {
        return EmbedRun::default();
    };
    run(app, held).await
}

async fn run(app: &App, _held: RunHeld) -> EmbedRun {
    #[expect(
        clippy::disallowed_methods,
        reason = "the organizations whose text is owed an embedding"
    )]
    let everyone = app.housekeeping();
    let now = app.store().now_millis();
    let store = everyone.store();
    let stale_before = app.search().embedder().resolved_before(now);
    let (unresolved, due) = match (
        store
            .embedding_orgs_to_resolve(stale_before, RESOLVES_A_RUN)
            .await,
        store.embedding_orgs_due(now, ORGS_A_RUN).await,
    ) {
        (Ok(unresolved), Ok(due)) => (unresolved, due),
        (Err(error), _) | (_, Err(error)) => {
            tracing::error!(%error, "the organizations owed embeddings could not be read");
            app.metrics().job_ran(Job::EmbedText, JobOutcome::Failed);
            return EmbedRun::default();
        }
    };
    let mut done = EmbedRun::default();
    let mut outcome = JobOutcome::Done;
    for org_id in unresolved {
        match contained(app, &org_id, |scoped| resolve(scoped, now)).await {
            Some(resolved) => done.add(resolved),
            None => outcome = JobOutcome::Failed,
        }
    }
    for org in due {
        let org_id = org.org_id;
        let served_id = org_id.clone();
        let served = contained(app, &org_id, |scoped| async move {
            scoped.store().serve_embedding_org(&served_id, now).await?;
            turn(scoped, now).await
        });
        match served.await {
            Some(turn) => done.add(turn),
            None => outcome = JobOutcome::Failed,
        }
    }
    app.metrics().job_ran(Job::EmbedText, outcome);
    done
}

/// `work` done behind the wall of `org_id`; `None` if the wall cannot be named.
async fn contained<T, F>(app: &App, org_id: &str, work: impl FnOnce(App) -> F) -> Option<T>
where
    T: Send + 'static,
    F: Future<Output = Result<T, AppError>> + Send + 'static,
{
    match app.in_organization(org_id) {
        Ok(scoped) => alone(org_id, work(scoped)).await,
        Err(error) => {
            tracing::error!(%error, %org_id, "an organization owed embeddings could not be reached");
            None
        }
    }
}

/// `work`, `org_id`'s, run as a task of its own: what it fails of, or a panic of it, is
/// logged and is `None`, and the job goes on to the next.
async fn alone<T: Send + 'static>(
    org_id: &str,
    work: impl Future<Output = Result<T, AppError>> + Send + 'static,
) -> Option<T> {
    match crate::scheduler::spawn_inheriting_scope(work.in_current_span()).await {
        Ok(Ok(done)) => Some(done),
        Ok(Err(error)) => {
            tracing::error!(%error, %org_id, "a turn of the embedding job failed");
            None
        }
        Err(error) => {
            tracing::error!(%error, %org_id, "a turn of the embedding job ended in a panic");
            None
        }
    }
}

/// Resolves the embeddings of the handle's organization again, and stores what they
/// resolve to, a model or none, where it changed; noted resolved at `now`. A turn of it
/// where something changed. One whose model was taken away and whose vectors are still
/// to go is left to its turns, which delete them first.
async fn resolve(app: App, now: i64) -> Result<EmbedRun, AppError> {
    let store = app.store();
    let org = store.embedding_org().await?;
    let rev = org.settings.revision;
    let route = app.embedding_route(&org).await?;
    let purging = org.settings.active.is_none() && org.settings.purge_pending;
    let changed = !purging && store.activate_embeddings(route.model(), rev).await?;
    store.note_embeddings_resolved(rev, now).await?;
    Ok(EmbedRun {
        orgs: usize::from(changed),
        ..EmbedRun::default()
    })
}

/// Whether the route of the handle's organization is still `route` at `revision`, read
/// again now.
struct RouteHolds<'a> {
    app: &'a App,
    route: &'a Route,
    revision: i64,
}

impl Still for RouteHolds<'_> {
    fn still(&self) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            let now = match self.app.store().embedding_org().await {
                Ok(org) if org.settings.revision == self.revision => {
                    self.app.embedding_route(&org).await
                }
                Ok(_) => return false,
                Err(error) => Err(error.into()),
            };
            matches!(now, Ok(now) if now == *self.route)
        })
    }
}

/// One organization's turn, as the module says: reloads fresh settings after `served_at`
/// is noted and guards every state mutation with its settings revision.
async fn turn(app: App, now: i64) -> Result<EmbedRun, AppError> {
    let embedder = Arc::clone(app.search().embedder());
    let store = app.store();
    let org = store.embedding_org().await?;
    let rev = org.settings.revision;
    let route = app.embedding_route(&org).await?;
    let active = org.settings.active.as_ref();
    let mut done = EmbedRun {
        orgs: 1,
        ..EmbedRun::default()
    };
    if route.model() != active {
        // Taken away by a change of endpoint, or of plan: every vector of before goes
        // first, as a model of the same name may be another's that no label tells apart.
        if active.is_none()
            && org.settings.purge_pending
            && store
                .purge_embeddings(&org.org_id, None, rev, PURGE_BATCH)
                .await?
                > 0
        {
            return Ok(done);
        }
        let why = match &route {
            Route::Lexical(why) => why.as_str(),
            Route::Platform { .. } | Route::Tenant { .. } => "a model",
        };
        tracing::info!(org_id = %org.org_id, now = why, "the model of an organization's embeddings changes");
        store.activate_embeddings(route.model(), rev).await?;
        store.note_embeddings_resolved(rev, now).await?;
        return Ok(done);
    }
    store.note_embeddings_resolved(rev, now).await?;
    if org.settings.purge_pending {
        store
            .purge_embeddings(&org.org_id, active, rev, PURGE_BATCH)
            .await?;
    }
    if org.settings.backfilling {
        store
            .backfill_embeddings(&org.org_id, BACKFILL_BATCH)
            .await?;
    }
    let (Some(model), Some(target)) = (
        active,
        Target::index(&route, embedder.service(), &org.org_id),
    ) else {
        return Ok(done);
    };
    let take_at = store.now_millis();
    let lease = millis(TURN_TIME + overrun(&target) + LEASE_PAST_TURN);
    let jobs = store
        .take_embedding_jobs(
            &org.org_id,
            take_at,
            take_at.saturating_add(lease),
            SOURCES_A_TURN,
        )
        .await?;
    if jobs.is_empty() {
        return Ok(done);
    }
    let still = RouteHolds {
        app: &app,
        route: &route,
        revision: rev,
    };
    let by = Instant::now() + TURN_TIME;
    let outcome = embed_jobs(&embedder, &target, model, &jobs, by, &still).await;
    done.add(record(&app, &embedder, &org.org_id, model, rev, &jobs, outcome).await?);
    Ok(done)
}

/// Records what became of `jobs`: their vectors written, their text's failure, or
/// given back; and the organization left alone if its provider stopped.
async fn record(
    app: &App,
    embedder: &Embedder,
    org_id: &str,
    model: &ModelId,
    revision: i64,
    jobs: &[TakenJob],
    (each, stopped): (Vec<Embedded>, Option<Failure>),
) -> Result<EmbedRun, AppError> {
    let store = app.store();
    let now = store.now_millis();
    let mut done = EmbedRun::default();
    let mut left = Vec::new();
    for (job, what) in jobs.iter().zip(each) {
        match what {
            Embedded::Vectors(vectors) => {
                if store
                    .write_embeddings(org_id, job, model, revision, &vectors)
                    .await?
                    == Written::Written
                {
                    done.written += 1;
                }
            }
            Embedded::Failed(failure) => {
                let retry_at =
                    retry_after(job.attempts).map(|wait| now.saturating_add(millis(wait)));
                tracing::warn!(%org_id, %failure, attempts = job.attempts, given_up = retry_at.is_none(), "a source's text was not embedded");
                store
                    .fail_embedding_job(org_id, job, failure.as_str(), retry_at, now)
                    .await?;
                done.failed += 1;
            }
            Embedded::Left => left.push(job.clone()),
        }
    }
    let due = if let Some(failure) = &stopped {
        let until = now.saturating_add(millis(embedder.pause_for(org_id)));
        tracing::warn!(%org_id, %failure, "the provider of an organization's embeddings failed; left alone for a while");
        store
            .pause_embedding_org(org_id, revision, until, failure.as_str())
            .await?;
        until
    } else {
        embedder.served(org_id);
        if done.written > 0 {
            store.clear_embedding_pause(org_id, revision).await?;
        }
        now
    };
    if !left.is_empty() {
        store.release_embedding_jobs(org_id, &left, due).await?;
        done.released = left.len();
    }
    Ok(done)
}

fn millis(wait: Duration) -> i64 {
    i64::try_from(wait.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_turn_that_fails_or_panics_is_logged_and_the_next_goes_on() {
        let panicked = alone::<u8>("a", async { panic!("a turn that panics") }).await;
        assert_eq!(panicked, None);
        let failed = alone::<u8>("b", async { Err(AppError::internal("a turn that fails")) }).await;
        assert_eq!(failed, None);
        assert_eq!(
            alone("c", async { Ok(3_u8) }).await,
            Some(3),
            "the next goes on"
        );
    }

    #[test]
    fn a_source_waits_longer_each_time_its_text_fails_and_is_given_up_past_the_most() {
        assert_eq!(retry_after(1), Some(FIRST_RETRY));
        assert_eq!(retry_after(2), Some(FIRST_RETRY * 2));
        assert_eq!(retry_after(7), Some(LONGEST_RETRY.min(FIRST_RETRY * 64)));
        assert_eq!(retry_after(MOST_ATTEMPTS), None);
        assert_eq!(retry_after(100), None);
    }
}
