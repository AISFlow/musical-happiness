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
mod snippet;
mod sources;

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

pub(crate) use find::unavailable;
pub use find::{Asked, AskedError, MAX_LIMIT, MAX_TEXT_CHARS};
pub(crate) use index::start_upkeep;
pub use index::tend;
pub use sources::{ScopeHoldsNoKind, Sources};

use limit::Limiter;

use crate::config::search::SearchSettings;

/// How many searches of the database run at once, of all users: each holds a
/// connection of the pool while its statement runs, and the pool serves everything
/// else too.
const DATABASE_SEARCHES_AT_ONCE: usize = 4;

/// The search of bodies, in the database.
#[derive(Debug)]
pub struct Search {
    /// How often one user may search.
    limiter: Limiter,
    /// How long a search may take, all its pages and checks together.
    timeout: Duration,
    /// The searches of the database that may run at once ([`DATABASE_SEARCHES_AT_ONCE`]).
    database_searches: Arc<tokio::sync::Semaphore>,
}

impl Search {
    /// The search the settings ask for: how often a user may search, and for how long.
    #[must_use]
    pub fn from_config(settings: &SearchSettings) -> Self {
        Self {
            limiter: Limiter::new(settings.search_requests_per_second),
            timeout: settings.timeout,
            database_searches: Arc::new(tokio::sync::Semaphore::new(DATABASE_SEARCHES_AT_ONCE)),
        }
    }

    /// Takes one search of `user_id`'s allowance ([`Limiter`]), and says when that
    /// search is to be answered by: for a search of the papers, which the database
    /// answers under that deadline. The wait before the next is the refusal.
    pub(crate) fn admit(&self, user_id: &str) -> Result<std::time::Instant, Duration> {
        self.limiter.take(user_id, Instant::now())?;
        Ok(std::time::Instant::now() + self.timeout)
    }
}
