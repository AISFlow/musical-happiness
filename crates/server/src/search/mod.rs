//! The search of what cards and pages say and of the papers of the library, in the
//! database: one search, under the wall between organizations, behind one API
//! (`App::search_workspace`), looking where its scope says (`sources`).
//!
//! The database answers the identifiers of what matches (`database`), and every card
//! and page it answers is then asked of the database as the user reaches it
//! (`App::check_hits`): what the user does not read now is left out. The papers are
//! 25B's search of them (`papers`). The two ranked lists join by their ranks (`fuse`),
//! where a list ranked by vectors would join too. A search that takes longer than its
//! time is stopped in the database and answered with a 503. The index job (`index`)
//! analyzes what a write left to it.

mod database;
mod find;
mod fuse;
mod index;
mod limit;
mod papers;
mod query;
mod sites;
mod snippet;
mod sources;
mod turn;

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

pub(crate) use find::unavailable;
pub use find::{Asked, AskedError, MAX_LIMIT, MAX_TEXT_CHARS};
pub(crate) use index::start_upkeep;
pub use index::tend;
pub use sources::{ScopeHoldsNoKind, Sources};
pub(crate) use turn::PapersAsked;

use limit::Limiter;
use sites::SiteSearches;

use crate::config::search::SearchSettings;

/// How many searches of the database run at once, of all users: each holds a
/// connection of the pool while its statement runs, and the pool serves everything
/// else too.
const DATABASE_SEARCHES_AT_ONCE: usize = 4;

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
}

impl Search {
    /// The search the settings ask for: how often a user may search, and for how long.
    #[must_use]
    pub fn from_config(settings: &SearchSettings) -> Self {
        Self {
            limiter: Limiter::new(settings.search_requests_per_second),
            timeout: settings.timeout,
            database_searches: Arc::new(tokio::sync::Semaphore::new(DATABASE_SEARCHES_AT_ONCE)),
            index_turns: std::sync::Mutex::default(),
            most_listed: settings.most_listed_containers,
            sites: SiteSearches::new(settings.search_requests_per_second),
        }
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
}
