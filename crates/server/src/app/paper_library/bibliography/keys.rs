//! The key each entry of a bibliography is written under: an item's own where it has one,
//! and none of them another's.
//!
//! Who has a key first is decided as `Store::resolve_citekeys` decides what `[@key]`
//! names: a paper shared in the workspace before a private one, then the one made first.
//! The order the items come in changes nothing, so one library is written under the same
//! keys whichever of its items changed last.

use std::collections::{HashMap, HashSet};

use fvoci_model::dav::library_item::{LibraryItem, LibraryVisibility};
use fvoci_model::paper::citekey::{CITEKEY_MAX_CHARS, Citekey};
use fvoci_store::paper::VisibleLibraryItemRow;

/// The key each of `rows` is written under, in the order of `rows`; no two are one key in
/// any case.
///
/// The keys the items have are given out first, so a key made here never takes one of
/// them: an item without a key, or whose key an item before it has, is written under the
/// first free one of its candidates ([`candidate`]).
pub(super) fn entry_keys(rows: &[VisibleLibraryItemRow]) -> Vec<Citekey> {
    let mut first: Vec<usize> = (0..rows.len()).collect();
    first.sort_by_cached_key(|&at| precedence(&rows[at].item));
    let mut taken: HashSet<String> = HashSet::with_capacity(rows.len());
    let mut keys: Vec<(usize, Citekey)> = Vec::with_capacity(rows.len());
    let mut keyless: Vec<(usize, Citekey)> = Vec::new();
    for at in first {
        let item = &rows[at].item;
        let own = item.citekey.as_deref().and_then(|key| key.parse().ok());
        match own {
            Some(key) if taken.insert(Citekey::folded(&key)) => keys.push((at, key)),
            Some(key) => keyless.push((at, key)),
            None => keyless.push((
                at,
                Citekey::generate(item.authors.as_deref(), item.year, item.title.as_deref()),
            )),
        }
    }
    // Where the search for each base goes on from: what it passed stays taken, so a
    // thousand items of one base look at each candidate once.
    let mut tried: HashMap<String, u32> = HashMap::new();
    for (at, base) in keyless {
        let attempt = tried.entry(base.folded()).or_default();
        // It ends: the candidates of a base all differ, and `taken` has no more than one
        // key for each row.
        let key = loop {
            let next = candidate(&base, *attempt);
            *attempt += 1;
            if let Some(key) = next.filter(|key| taken.insert(key.folded())) {
                break key;
            }
        };
        keys.push((at, key));
    }
    keys.sort_unstable_by_key(|(at, _)| *at);
    keys.into_iter().map(|(_, key)| key).collect()
}

/// What sorts an item before another that wants its key: `Store::resolve_citekeys`'s order.
fn precedence(item: &LibraryItem) -> (bool, i64, &str, String, &str) {
    (
        item.visibility == LibraryVisibility::Owner,
        item.created_at,
        &item.owner_id,
        item.library_id.to_string(),
        item.item_key.as_str(),
    )
}

/// The `attempt`-th key tried for `base`: the 702 of [`Citekey::candidate`], `base` to
/// `base-zz`, and past them its number, from `base-703` on, cut to fit the same way.
fn candidate(base: &Citekey, attempt: u32) -> Option<Citekey> {
    if let Some(lettered) = base.candidate(attempt) {
        return Some(lettered);
    }
    let suffix = format!("-{}", u64::from(attempt) + 1);
    let room = CITEKEY_MAX_CHARS.saturating_sub(suffix.len());
    let head = base.as_str().get(..room).unwrap_or(base.as_str());
    let head = head.trim_end_matches([':', '.', '+', '-']);
    format!("{head}{suffix}").parse().ok()
}

#[cfg(test)]
mod tests;
