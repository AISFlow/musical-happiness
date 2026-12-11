//! The limits on the searches of published sites (`searchPublicSite`), which anybody
//! asks without an account: how often one client address asks, and how many run at once.
//!
//! A search of a site is one statement over the letters of every page or card of its
//! container, and it holds a connection of the pool until it ends or its time runs out.
//! The pool serves every organization, so the searches of all sites together run
//! [`SITE_SEARCHES_AT_ONCE`] at a time; a search that gets no turn before its time is
//! up is not asked at all. Each takes one of the turns of the searches of the database
//! ([`super::DATABASE_SEARCHES_AT_ONCE`]) too, by the search's time, as a member's does:
//! the pool holds no more searches than those turns, and readers without an account
//! hold no more than their own turns of them, so they never starve the members. A
//! client address (an IPv4 address, or the /64 of an IPv6 address, as the
//! login limiter counts them) searches at the rate a user does
//! (`search_requests_per_second`).

use std::net::IpAddr;

use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::Instant;

use super::limit::Limiter;
use crate::auth::limiter::AddressKey;
use crate::error::AppError;

/// How many searches of sites run at once, of all sites and all readers.
pub(crate) const SITE_SEARCHES_AT_ONCE: usize = 2;

/// The limits on the searches of published sites, as the module says.
#[derive(Debug)]
pub(crate) struct SiteSearches {
    /// How often one client address searches.
    addresses: Limiter<AddressKey>,
    /// The searches that may run at once ([`SITE_SEARCHES_AT_ONCE`]).
    turns: Semaphore,
}

impl SiteSearches {
    /// The limits for addresses that may search `per_second` times a second (0: as often
    /// as they like).
    pub(super) fn new(per_second: u32) -> Self {
        Self {
            addresses: Limiter::new(per_second),
            turns: Semaphore::new(SITE_SEARCHES_AT_ONCE),
        }
    }

    /// Counts a search from `address`. A request without an address (the administration
    /// socket) is not limited.
    ///
    /// # Errors
    ///
    /// Returns 429, with the wait, for an address that searched too often.
    pub(crate) fn admit(&self, address: Option<IpAddr>) -> Result<(), AppError> {
        let Some(address) = address else {
            return Ok(());
        };
        self.addresses
            .take(&AddressKey::from(address), Instant::now())
            .map_err(AppError::rate_limited)
    }

    /// A turn to search, held until it is dropped, once one is free; `None` if none is
    /// free by `by`.
    pub(crate) async fn turn(&self, by: std::time::Instant) -> Option<SemaphorePermit<'_>> {
        match tokio::time::timeout_at(by.into(), self.turns.acquire()).await {
            Ok(Ok(turn)) => Some(turn),
            // The time ran out; the turns are never closed, so no other error comes.
            Ok(Err(_)) | Err(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv6Addr;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_search_waits_for_a_turn_only_until_its_time_is_up() {
        let searches = SiteSearches::new(0);
        let soon = || std::time::Instant::now() + Duration::from_millis(50);
        let mut held = Vec::new();
        for _ in 0..SITE_SEARCHES_AT_ONCE {
            held.push(searches.turn(soon()).await.expect("a free turn"));
        }
        assert!(
            searches.turn(soon()).await.is_none(),
            "every turn is taken until the time is up"
        );
        held.pop();
        assert!(
            searches.turn(soon()).await.is_some(),
            "a turn given back is taken"
        );
    }

    #[test]
    fn the_addresses_of_one_ipv6_network_search_at_one_rate() {
        let searches = SiteSearches::new(1);
        let in_network = |host: u16| {
            Some(IpAddr::V6(Ipv6Addr::new(
                0x2001, 0xdb8, 0, 1, 0, 0, 0, host,
            )))
        };
        searches.admit(in_network(1)).expect("the first");
        searches.admit(in_network(2)).expect("the second, at once");
        let refused = searches
            .admit(in_network(3))
            .expect_err("a third host of the same /64");
        assert_eq!(refused.status(), 429);
        let elsewhere = Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 2, 0, 0, 0, 1)));
        searches.admit(elsewhere).expect("another /64");
        searches.admit(None).expect("no address is not limited");
    }
}
