//! Where the ranked lists of what a search found join into one: reciprocal rank fusion
//! (RRF, Cormack, Clarke and Büttcher 2009). Each list gives what it holds `1 / (k +
//! rank)`, its first at rank 1; what more than one list holds adds those up; the sums
//! rank the one list. Ranks alone count, so lists ranked on scales that do not compare
//! join without being scaled to each other: the blocks' `ts_rank` and the papers'
//! today, and a list ranked by vectors where one joins them (26B).

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;

/// The `k` of RRF: how little the first places outweigh those after them.
pub(super) const RRF_K: f64 = 60.0;

/// An item of the one list, as it is being scored.
struct Fused<T> {
    score: f64,
    /// Its best rank in any list.
    rank: usize,
    /// The first list that holds it.
    list: usize,
    item: T,
}

/// One list of what `lists` hold, the best first: each item once by its `key`, as the
/// first list that holds it has it, ranked by the sum of `1 / (k + rank)` over the
/// lists. Of two whose sums are the same, the one a list ranks higher comes first; of
/// those, the one of the earlier list.
pub(super) fn fuse<T, K: Eq + Hash>(lists: Vec<Vec<T>>, key: impl Fn(&T) -> K, k: f64) -> Vec<T> {
    let mut at: HashMap<K, usize> = HashMap::new();
    let mut fused: Vec<Fused<T>> = Vec::new();
    for (list, items) in lists.into_iter().enumerate() {
        let mut rank = 0.0_f64;
        for (place, item) in items.into_iter().enumerate() {
            rank += 1.0;
            let score = 1.0 / (k + rank);
            match at.entry(key(&item)) {
                Entry::Occupied(seen) => {
                    let one = &mut fused[*seen.get()];
                    one.score += score;
                    one.rank = one.rank.min(place);
                }
                Entry::Vacant(slot) => {
                    slot.insert(fused.len());
                    fused.push(Fused {
                        score,
                        rank: place,
                        list,
                        item,
                    });
                }
            }
        }
    }
    fused.sort_by(|first, second| {
        second
            .score
            .total_cmp(&first.score)
            .then(first.rank.cmp(&second.rank))
            .then(first.list.cmp(&second.list))
    });
    fused.into_iter().map(|one| one.item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fused(lists: &[&[&'static str]]) -> Vec<&'static str> {
        fuse(
            lists.iter().map(|list| list.to_vec()).collect(),
            |item| *item,
            RRF_K,
        )
    }

    #[test]
    fn lists_that_hold_nothing_alike_take_turns_the_earlier_first() {
        assert_eq!(
            fused(&[&["a", "b", "c"], &["x", "y"]]),
            ["a", "x", "b", "y", "c"]
        );
        assert_eq!(fused(&[&[], &["x", "y"]]), ["x", "y"]);
        assert_eq!(fused(&[&["a", "b"]]), ["a", "b"]);
        assert_eq!(fused(&[&[], &[]]), Vec::<&str>::new());
    }

    #[test]
    fn what_two_lists_hold_adds_up_and_comes_once() {
        // c: 1/63 + 1/61, above a's 1/61; b and y tie at 1/62, b's list first.
        assert_eq!(
            fused(&[&["a", "b", "c"], &["c", "y"]]),
            ["c", "a", "b", "y"]
        );
        // Held third by both, it is above what one alone holds second.
        let sum = 2.0 / (RRF_K + 3.0);
        assert!(sum > 1.0 / (RRF_K + 1.0), "{sum}");
        assert_eq!(
            fused(&[&["a", "b", "c"], &["x", "y", "c"]]),
            ["c", "a", "x", "b", "y"]
        );
    }

    #[test]
    fn an_item_is_kept_as_the_first_list_that_holds_it_has_it() {
        let lists = vec![vec![("a", 1)], vec![("b", 2), ("a", 3)]];
        assert_eq!(fuse(lists, |(name, _)| *name, RRF_K), [("a", 1), ("b", 2)]);
    }
}
