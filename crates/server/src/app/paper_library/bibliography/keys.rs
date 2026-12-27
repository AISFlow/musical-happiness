//! The key each entry of a bibliography is written under: an item's own where it has one,
//! and none of them another's.
//!
//! Who has a key first is decided as `Store::resolve_citekeys` decides what `[@key]`
//! names: a paper shared in the workspace before a private one, then the one made first.
//! The order the items come in changes nothing, so one library is written under the same
//! keys whichever of its items changed last.

use std::collections::{BTreeSet, HashMap, HashSet};

use fvoci_model::paper::citekey::{CITEKEY_MAX_CHARS, Citekey};
use fvoci_store::paper::{ExportKey, ItemToExport};

/// The key each of `items` is written under, in their order; no two are one key in any
/// case, and none is one of `reserved` (folded).
///
/// The keys the items have are given out first, so a key made here never takes one of
/// them: an item without a key, or whose key an item before it has, is written under the
/// first free one of its candidates ([`candidate`]).
pub(super) fn entry_keys(items: &[ItemToExport], reserved: HashSet<String>) -> Vec<Citekey> {
    let mut first: Vec<usize> = (0..items.len()).collect();
    first.sort_by_cached_key(|&at| precedence(&items[at]));
    let mut taken = reserved;
    let mut keys: Vec<(usize, Citekey)> = Vec::with_capacity(items.len());
    let mut keyless: Vec<(usize, Citekey)> = Vec::new();
    for at in first {
        match &items[at].key {
            ExportKey::Own(key) if taken.insert(key.folded()) => keys.push((at, key.clone())),
            ExportKey::Own(key) | ExportKey::Made(key) => keyless.push((at, key.clone())),
        }
    }
    // Where the search for each base goes on from: what it passed stays taken, so a
    // thousand items of one base look at each candidate once.
    let mut tried: HashMap<String, u32> = HashMap::new();
    for (at, base) in keyless {
        let attempt = tried.entry(base.folded()).or_default();
        // It ends: the candidates of a base all differ, and `taken` has no more than one
        // key for each item and those reserved.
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
fn precedence(item: &ItemToExport) -> (bool, i64, &str, String, &str) {
    (
        !item.is_shared,
        item.created_at,
        &item.owner_id,
        item.library_id.to_string(),
        item.item_key.as_str(),
    )
}

/// The longest suffix of a [`candidate`]: `-` and a `u32`.
const SUFFIX_MAX_CHARS: usize = 11;

/// The `attempt`-th key tried for `base`: the 702 of [`Citekey::candidate`], `base` to
/// `base-zz`, and past them its number, from `base-703` on, cut to fit the same way.
fn candidate(base: &Citekey, attempt: u32) -> Option<Citekey> {
    if let Some(lettered) = base.candidate(attempt) {
        return Some(lettered);
    }
    let suffix = format!("-{}", u64::from(attempt) + 1);
    let head = cut(
        base.as_str(),
        CITEKEY_MAX_CHARS.saturating_sub(suffix.len()),
    );
    format!("{head}{suffix}").parse().ok()
}

/// `base`, which is ASCII, cut to `room` characters and ended where a suffix may follow.
fn cut(base: &str, room: usize) -> &str {
    let head = base.get(..room).unwrap_or(base);
    head.trim_end_matches([':', '.', '+', '-'])
}

/// What the keys tried for `items` are made of, folded: each is one of these, or one of
/// them with a suffix (`Store::citekeys_from`). None for a shared paper's own key, which no
/// other paper shared in the workspace has and it keeps from every private one.
pub(super) fn stems(items: &[ItemToExport]) -> Vec<String> {
    let mut stems = BTreeSet::new();
    for item in items {
        let base = match &item.key {
            ExportKey::Own(_) if item.is_shared => continue,
            ExportKey::Own(key) | ExportKey::Made(key) => key.folded(),
        };
        if base.len() + SUFFIX_MAX_CHARS > CITEKEY_MAX_CHARS {
            for suffix in 2..=SUFFIX_MAX_CHARS {
                stems.insert(cut(&base, CITEKEY_MAX_CHARS - suffix).to_owned());
            }
        }
        stems.insert(base);
    }
    stems.into_iter().collect()
}

/// Of the keys `found` in the scope of an export, folded and each with whether its paper is
/// shared, those of papers that are not among `items`: `[@key]` names them, whether the
/// export has room for them or not.
///
/// The key an item of the export has is its own whatever private paper past it has the
/// same, but a private item's is still the shared paper's.
pub(super) fn left_out(found: Vec<(String, bool)>, items: &[ItemToExport]) -> HashSet<String> {
    let mut left: HashSet<(String, bool)> = found.into_iter().collect();
    for item in items {
        if let ExportKey::Own(key) = &item.key {
            left.remove(&(key.folded(), false));
            if item.is_shared {
                left.remove(&(key.folded(), true));
            }
        }
    }
    left.into_iter().map(|(key, _)| key).collect()
}

#[cfg(test)]
mod tests;
