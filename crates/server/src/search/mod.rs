//! The search of what cards and pages say and of the papers of the library, in the
//! database: one search, under the wall between organizations, behind one API
//! (`App::search_workspace`), looking where its scope says (`sources`).
//!
//! The database answers the identifiers of what matches (`database`), and every card
//! and page it answers is then asked of the database as the user reaches it
//! (`App::check_hits`): what the user does not read now is left out. The papers are
//! 25B's search of them (`papers`). The two ranked lists join by their ranks (`fuse`),
//! where the list ranked by vectors joins too (`embed`). A search that takes longer
//! than its time is stopped in the database and answered with a 503. The index job
//! (`index`) analyzes what a write left to it; the embedding job (`embed`) embeds it.

mod card_key;
mod database;
mod embed;
mod find;
mod fuse;
mod hybrid;
mod index;
mod limit;
mod papers;
mod query;
mod similar;
mod sites;
mod snippet;
mod sources;
mod turn;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;

pub use embed::{EmbedRun, tend_embeddings};
pub(crate) use find::unavailable;
pub use find::{Asked, AskedError, MAX_LIMIT, MAX_TEXT_CHARS};
pub use hybrid::Found;
pub(crate) use index::start_upkeep;
pub use index::tend;
pub use similar::SIMILAR_PAPERS;
pub use sources::{ScopeHoldsNoKind, Sources};
pub(crate) use turn::PapersAsked;

use limit::Limiter;
use sites::SiteSearches;

use crate::config::search::SearchSettings;
use crate::error::AppError;

/// How many searches of the database run at once, of all users: each holds a
/// connection of the pool while its statement runs, and the pool serves everything
/// else too.
const DATABASE_SEARCHES_AT_ONCE: usize = 4;
/// How many of [`DATABASE_SEARCHES_AT_ONCE`] the searches' asks of their vectors may hold
/// at once: a vector table held or slow keeps no more than these, and the words of every
/// search have the rest. An ask that finds none free is not asked (`busy`).
const VECTOR_SEARCHES_AT_ONCE: usize = 2;
/// How many of [`DATABASE_SEARCHES_AT_ONCE`] the workspace assistant's readings of its
/// sources may hold at once: a reading cut off at its time gives its turn of the hour
/// back, and the other searches of the server keep the rest.
const ASSISTANT_READS_AT_ONCE: usize = 2;

/// The search of bodies, in the database.
#[derive(Debug)]
pub struct Search {
    /// How often one user may search.
    limiter: Limiter<String>,
    /// How long a search may take, all its pages and checks together.
    timeout: Duration,
    /// The searches of the database that may run at once ([`DATABASE_SEARCHES_AT_ONCE`]).
    database_searches: Arc<tokio::sync::Semaphore>,
    /// What the index job keeps from one run to the next.
    index_turns: std::sync::Mutex<index::Turns>,
    /// The most containers a statement names (`SearchSettings::most_listed_containers`).
    most_listed: usize,
    /// The searches of published sites, apart from those of members.
    sites: SiteSearches,
    /// The assistant's readings that may run at once ([`ASSISTANT_READS_AT_ONCE`]).
    assistant_reads: Arc<tokio::sync::Semaphore>,
    /// The asks of vectors that may run at once ([`VECTOR_SEARCHES_AT_ONCE`]).
    vector_searches: Arc<tokio::sync::Semaphore>,
    /// The embeddings: the platform's service and the lanes' bounds.
    embedder: Arc<embed::Embedder>,
}

impl Search {
    /// The search the settings ask for: how often a user may search, for how long, and
    /// the platform's embedding service.
    ///
    /// # Errors
    ///
    /// Returns an error naming the key if the embedding service's settings are not
    /// what they must be, or its clients cannot be built.
    pub fn from_config(settings: &SearchSettings) -> anyhow::Result<Self> {
        let embedder = embed::Embedder::new(settings.embed_service()?)?;
        Ok(Self {
            limiter: Limiter::new(settings.search_requests_per_second),
            timeout: settings.timeout,
            database_searches: Arc::new(tokio::sync::Semaphore::new(DATABASE_SEARCHES_AT_ONCE)),
            index_turns: std::sync::Mutex::default(),
            most_listed: settings.most_listed_containers,
            sites: SiteSearches::new(settings.search_requests_per_second),
            assistant_reads: Arc::new(tokio::sync::Semaphore::new(ASSISTANT_READS_AT_ONCE)),
            vector_searches: Arc::new(tokio::sync::Semaphore::new(VECTOR_SEARCHES_AT_ONCE)),
            embedder: Arc::new(embedder),
        })
    }

    /// The embeddings.
    pub(crate) fn embedder(&self) -> &Arc<embed::Embedder> {
        &self.embedder
    }

    /// `with` of what the index job keeps from one run to the next, held for it alone.
    fn turns<T>(&self, with: impl FnOnce(&mut index::Turns) -> T) -> T {
        with(
            &mut self
                .index_turns
                .lock()
                .expect("the lock of the index job's turns is not poisoned"),
        )
    }

    /// Takes one search of `user_id`'s allowance ([`Limiter`]), and says when that
    /// search is to be answered by: for a search of the papers, asked under that
    /// deadline in a turn of the searches of the database (`App::papers_in_turn`). The
    /// wait before the next is the refusal.
    pub(crate) fn admit(&self, user_id: &str) -> Result<std::time::Instant, Duration> {
        self.limiter.take(user_id, Instant::now())?;
        Ok(std::time::Instant::now() + self.timeout)
    }

    /// The limits on the searches of published sites.
    pub(crate) fn sites(&self) -> &SiteSearches {
        &self.sites
    }

    /// Counts a search of the database other than a search of bodies (the workspace
    /// assistant's reading of its sources) against `user_id`'s allowance: the same one
    /// every search of theirs takes from.
    ///
    /// # Errors
    ///
    /// Returns a 429 for a user who searches too often.
    pub(crate) fn count(&self, user_id: &str) -> Result<(), AppError> {
        self.limiter
            .take(user_id, Instant::now())
            .map_err(AppError::rate_limited)
    }

    /// When a search of the database begun now is to be over: the time of a search.
    pub(crate) fn deadline(&self) -> Instant {
        Instant::now() + self.timeout
    }

    /// One of the searches of the database that may run at once
    /// ([`DATABASE_SEARCHES_AT_ONCE`]), once it is free; `None` if none is by `by`. It
    /// is held for as long as the statement runs: a task that runs it owns it.
    pub(crate) async fn database_turn(&self, by: Instant) -> Option<OwnedSemaphorePermit> {
        let turn = Arc::clone(&self.database_searches);
        let Ok(Ok(turn)) = tokio::time::timeout_at(by, turn.acquire_owned()).await else {
            return None;
        };
        Some(turn)
    }

    /// One of the searches of the database that may run at once, for a reading of the
    /// workspace assistant's sources, and one of the [`ASSISTANT_READS_AT_ONCE`] of them,
    /// once both are free; `None` if they are not by `by`. Both are held as
    /// [`Search::database_turn`]'s is.
    pub(crate) async fn assistant_turn(&self, by: Instant) -> Option<[OwnedSemaphorePermit; 2]> {
        let reads = Arc::clone(&self.assistant_reads);
        let Ok(Ok(read)) = tokio::time::timeout_at(by, reads.acquire_owned()).await else {
            return None;
        };
        Some([read, self.database_turn(by).await?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_assistant_holds_no_more_than_its_share_of_the_searches_of_the_database() {
        let search = Search::from_config(&SearchSettings::default()).expect("a search");
        let soon = || Instant::now() + Duration::from_millis(50);
        let first = search.assistant_turn(soon()).await.expect("one reading");
        let second = search.assistant_turn(soon()).await.expect("another");
        assert!(
            search.assistant_turn(soon()).await.is_none(),
            "a third reading waits for one of the two"
        );
        let others = [
            search.database_turn(soon()).await,
            search.database_turn(soon()).await,
        ];
        assert!(
            others.iter().all(Option::is_some),
            "the other searches keep theirs"
        );
        drop((first, second));
        drop(others);
        assert!(
            search.assistant_turn(soon()).await.is_some(),
            "and once given back"
        );
    }
}
