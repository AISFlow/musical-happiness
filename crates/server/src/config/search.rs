//! How a search of the database is held: how often one user may search, and how long a
//! search may take. Neither is a key of the configuration file or of the environment:
//! the search is the database's, and only the tests change them.

use std::time::Duration;

use serde::Deserialize;

/// How long a search may take ([`SearchSettings::timeout`]).
const SEARCH_TIMEOUT: Duration = Duration::from_secs(3);

/// How many searches a user may make in a second
/// ([`SearchSettings::search_requests_per_second`]).
const SEARCHES_PER_SECOND: u32 = 5;

/// The most containers a search names in its statement
/// ([`SearchSettings::most_listed_containers`]): one bound value each, well within what
/// the database binds.
pub(crate) const MOST_LISTED_CONTAINERS: usize = 10_000;

/// How searches are held, flattened into the configuration with no key of its own.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct SearchSettings {
    /// How many searches a user, or an address searching a site, may make in a second,
    /// and twice as many at once after a pause; 0 for no limit. Five. Not a key: the
    /// tests set it.
    #[serde(skip)]
    pub search_requests_per_second: u32,
    /// How long a search may take, all its statements together: three seconds. Not a
    /// key: the tests shorten it.
    #[serde(skip)]
    pub timeout: Duration,
    /// The most containers a search names in its statement: a user who reads more is
    /// searched for in the whole workspace, and every hit is then checked against what
    /// they read. 10,000. Not a key: the tests lower it, to reach that path.
    #[serde(skip)]
    pub most_listed_containers: usize,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            search_requests_per_second: SEARCHES_PER_SECOND,
            timeout: SEARCH_TIMEOUT,
            most_listed_containers: MOST_LISTED_CONTAINERS,
        }
    }
}
