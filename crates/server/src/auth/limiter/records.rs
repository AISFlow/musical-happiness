//! The failures the limiter keeps: by pair, by account and by address, how one more is
//! counted, and how room is made for it.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use super::{AccountKey, AddressKey, Limits, MAX_RECORDS};

#[derive(Debug, Clone, Copy)]
pub(super) struct PairRecord {
    failures: u32,
    pub(super) blocked_until: Instant,
    last_failure: Instant,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AccountRecord {
    failures: u32,
    pub(super) locked_until: Option<Instant>,
    last_failure: Instant,
}

#[derive(Debug, Default)]
pub(super) struct AddressRecord {
    /// When the attempts of the last minute were made.
    pub(super) attempts: VecDeque<Instant>,
    /// Whether an attempt of this address is in progress.
    pub(super) busy: bool,
}

#[derive(Debug, Default)]
pub(super) struct Records {
    pub(super) pairs: HashMap<(AccountKey, AddressKey), PairRecord>,
    pub(super) accounts: HashMap<AccountKey, AccountRecord>,
    pub(super) addresses: HashMap<AddressKey, AddressRecord>,
}

/// Counts one more failure of an address at a name, and makes the address wait once the
/// free ones are used up.
pub(super) fn count_pair_failure(
    pairs: &mut HashMap<(AccountKey, AddressKey), PairRecord>,
    pair: (AccountKey, AddressKey),
    limits: Limits,
    now: Instant,
) {
    if !pairs.contains_key(&pair) {
        make_room(
            pairs,
            |record| {
                record.blocked_until <= now
                    && now.duration_since(record.last_failure) >= limits.pair_max_delay
            },
            |record| record.blocked_until <= now,
            |record| record.last_failure,
        );
        if pairs.len() >= MAX_RECORDS {
            return;
        }
    }
    let record = pairs.entry(pair).or_insert(PairRecord {
        failures: 0,
        blocked_until: now,
        last_failure: now,
    });
    record.failures = record.failures.saturating_add(1);
    record.last_failure = now;
    if record.failures > limits.pair_free_failures {
        let doublings = record.failures - limits.pair_free_failures - 1;
        let delay = limits
            .pair_base_delay
            .checked_mul(2_u32.saturating_pow(doublings))
            .unwrap_or(limits.pair_max_delay)
            .min(limits.pair_max_delay);
        // No more than `LONGEST_WAIT` ahead: see `LoginLimiter::new`.
        record.blocked_until = now + delay;
    }
}

/// Counts one more failure at a name from anywhere, and locks the name at the number
/// that is too many.
pub(super) fn count_account_failure(
    accounts: &mut HashMap<AccountKey, AccountRecord>,
    account: AccountKey,
    limits: Limits,
    now: Instant,
) {
    if !accounts.contains_key(&account) {
        make_room(
            accounts,
            |record| {
                record.locked_until.is_none_or(|until| until <= now)
                    && now.duration_since(record.last_failure) >= limits.account_lock
            },
            // Never evict an actively locked account when dummy names flood the table (`H-4`).
            |record| record.locked_until.is_none_or(|until| until <= now),
            |record| record.last_failure,
        );
        if accounts.len() >= MAX_RECORDS {
            return;
        }
    }
    let record = accounts.entry(account).or_insert(AccountRecord {
        failures: 0,
        locked_until: None,
        last_failure: now,
    });
    record.failures = record.failures.saturating_add(1);
    record.last_failure = now;
    if record.failures >= limits.account_max_failures {
        // No more than `LONGEST_WAIT` ahead: see `LoginLimiter::new`.
        record.locked_until = Some(now + limits.account_lock);
        // The count starts over when the lock ends.
        record.failures = 0;
    }
}

/// Makes room for one more record where there are [`MAX_RECORDS`]: the records that say
/// nothing any more go, and if all still say something, up to the tenth of the
/// `evictable` ones that were touched longest ago, by `last_touched`. Active locks
/// (`!evictable(record)`) are never evicted (`H-4`).
pub(super) fn make_room<K: std::hash::Hash + Eq + Copy, V>(
    records: &mut HashMap<K, V>,
    says_nothing: impl Fn(&V) -> bool,
    evictable: impl Fn(&V) -> bool,
    last_touched: impl Fn(&V) -> Instant,
) {
    if records.len() < MAX_RECORDS {
        return;
    }
    records.retain(|_, record| !says_nothing(record));
    if records.len() >= MAX_RECORDS {
        for key in oldest(records, MAX_RECORDS / 10, evictable, last_touched) {
            records.remove(&key);
        }
    }
}

/// The keys of up to `count` evictable records that were touched longest ago.
fn oldest<K: Copy, V>(
    records: &HashMap<K, V>,
    count: usize,
    evictable: impl Fn(&V) -> bool,
    last_touched: impl Fn(&V) -> Instant,
) -> Vec<K> {
    let mut by_age: Vec<(Instant, K)> = records
        .iter()
        .filter(|(_, record)| evictable(record))
        .map(|(key, record)| (last_touched(record), *key))
        .collect();
    if count < by_age.len() {
        by_age.select_nth_unstable_by_key(count, |(touched, _)| *touched);
        by_age.truncate(count);
    }
    by_age.into_iter().map(|(_, key)| key).collect()
}
