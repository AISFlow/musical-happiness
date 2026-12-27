use std::collections::BTreeMap;

use super::*;

const READER: &str = "00000000-0000-0000-0000-000000000002";
const OTHER: &str = "00000000-0000-0000-0000-000000000001";

/// The `number`-th item of the reader, private, made `number` ms after the first.
fn item(number: usize, citekey: Option<&str>) -> ItemToExport {
    let key = |key: &str| key.parse().expect("a key");
    ItemToExport {
        owner_id: READER.to_owned(),
        library_id: "users/1".parse().expect("a library"),
        item_key: format!("{number:08}").parse().expect("an item key"),
        is_shared: false,
        created_at: i64::try_from(number).expect("few items"),
        key: citekey.map_or_else(
            || ExportKey::Made(key("kim2024graph")),
            |own| ExportKey::Own(key(own)),
        ),
    }
}

/// `item` as another member's, shared in the workspace.
fn shared(mut item: ItemToExport) -> ItemToExport {
    item.owner_id = OTHER.to_owned();
    item.is_shared = true;
    item
}

/// The key of each of `rows` by its item key, all of them different in any case.
fn keyed(rows: &[ItemToExport]) -> BTreeMap<String, String> {
    let keys = entry_keys(rows, HashSet::new());
    assert_eq!(keys.len(), rows.len());
    let folds: HashSet<String> = keys.iter().map(Citekey::folded).collect();
    assert_eq!(folds.len(), keys.len(), "no two entries of one key");
    rows.iter()
        .zip(keys)
        .map(|(row, key)| (row.item_key.as_str().to_owned(), key.as_str().to_owned()))
        .collect()
}

/// `rows` in every order asked of a mapping that is to be the same: as they are, turned
/// round, and dealt out by steps that share no factor with their number.
fn in_other_orders(rows: &[ItemToExport]) -> [Vec<ItemToExport>; 2] {
    let reversed = rows.iter().rev().cloned().collect();
    let step = [7_919, 7_907]
        .into_iter()
        .find(|step| !rows.len().is_multiple_of(*step))
        .expect("primes");
    let dealt = (0..rows.len())
        .map(|at| rows[(at * step) % rows.len()].clone())
        .collect();
    [reversed, dealt]
}

#[test]
fn a_key_an_item_has_is_never_given_to_another() {
    // The keyless ones are the older, and come first: they pass over the keys below them.
    let rows = [
        item(1, None),
        item(2, None),
        item(3, None),
        item(4, Some("Kim2024Graph-B")),
        item(5, Some("kim2024graph")),
    ];
    let keys = keyed(&rows);
    assert_eq!(keys["00000004"], "Kim2024Graph-B");
    assert_eq!(keys["00000005"], "kim2024graph");
    assert_eq!(keys["00000001"], "kim2024graph-c");
    assert_eq!(keys["00000002"], "kim2024graph-d");
    assert_eq!(keys["00000003"], "kim2024graph-e");
    for other in in_other_orders(&rows) {
        assert_eq!(keyed(&other), keys);
    }
}

#[test]
fn a_shared_paper_has_a_key_before_a_private_one_made_earlier() {
    let rows = [
        item(1, Some("lee2020")),
        shared(item(2, Some("LEE2020"))),
        item(3, None),
        shared(item(4, None)),
    ];
    let keys = keyed(&rows);
    assert_eq!(keys["00000002"], "LEE2020");
    assert_eq!(keys["00000001"], "lee2020-b");
    assert_eq!(keys["00000004"], "kim2024graph");
    assert_eq!(keys["00000003"], "kim2024graph-b");
    for other in in_other_orders(&rows) {
        assert_eq!(keyed(&other), keys);
    }
    // One made as early as another goes by its owner, its library and its item key.
    let mut twin = shared(item(9, None));
    twin.created_at = 1;
    let tied = [item(1, None), twin, shared(item(1, None))];
    let keys = entry_keys(&tied, HashSet::new());
    let keys: Vec<&str> = keys.iter().map(Citekey::as_str).collect();
    assert_eq!(keys, ["kim2024graph-c", "kim2024graph-b", "kim2024graph"]);
}

#[test]
fn a_thousand_items_of_one_key_go_on_past_the_letters() {
    let rows: Vec<_> = (0..1_000)
        .map(|number| item(number, (number == 999).then_some("kim2024graph-800")))
        .collect();
    let keys = keyed(&rows);
    assert_eq!(keys["00000000"], "kim2024graph");
    assert_eq!(keys["00000701"], "kim2024graph-zz");
    assert_eq!(keys["00000702"], "kim2024graph-703");
    // The number another has is passed over like a letter.
    assert_eq!(keys["00000798"], "kim2024graph-799");
    assert_eq!(keys["00000799"], "kim2024graph-801");
    assert_eq!(keys["00000999"], "kim2024graph-800");
    for other in in_other_orders(&rows) {
        assert_eq!(keyed(&other), keys);
    }
}

#[test]
fn the_longest_keys_are_cut_to_fit_and_still_differ() {
    // The 96th character is a mark no key ends with: it goes with what is cut after it.
    let long = format!("{}:{}", "k".repeat(95), "end4");
    assert_eq!(long.len(), CITEKEY_MAX_CHARS);
    let base: Citekey = long.parse().expect("a key");
    let numbered = candidate(&base, 702).expect("past the letters");
    assert_eq!(numbered.as_str(), format!("{}-703", "k".repeat(95)));
    let far = candidate(&base, u32::MAX).expect("the last");
    assert_eq!(far.as_str().split_once('-').expect("cut").1, "4294967296");
    // Keys that are one but for the end that is cut share their candidates.
    let rows: Vec<_> = (0..800)
        .flat_map(|pair| {
            let key = format!("{}{pair:04}", "k".repeat(96));
            [
                shared(item(pair, Some(&key))),
                item(pair + 1_000, Some(&key)),
            ]
        })
        .collect();
    let keys = keyed(&rows);
    assert!(keys.values().all(|key| key.len() <= CITEKEY_MAX_CHARS));
    for other in in_other_orders(&rows) {
        assert_eq!(keyed(&other), keys);
    }
}

#[test]
fn no_items_have_no_keys() {
    assert_eq!(entry_keys(&[], HashSet::new()), []);
}

#[test]
fn a_key_reserved_is_given_to_none() {
    let rows = [item(1, Some("Lee2020")), item(2, None), item(3, None)];
    let reserved = ["lee2020", "kim2024graph-b"].map(str::to_owned);
    let keys = entry_keys(&rows, reserved.into());
    let keys: Vec<&str> = keys.iter().map(Citekey::as_str).collect();
    assert_eq!(keys, ["Lee2020-b", "kim2024graph", "kim2024graph-c"]);
}

/// Each key tried for an item is found by its stems: as one, or as one with a suffix.
#[test]
fn every_key_tried_has_a_stem() {
    let bases = [
        "kim2024graph".to_owned(),
        "Lee2020-b".to_owned(),
        "k".repeat(CITEKEY_MAX_CHARS),
        format!("{}:{}", "k".repeat(95), "end4"),
        format!("{}-{}", "k".repeat(88), "+-end.xyz.w"),
        "k".repeat(CITEKEY_MAX_CHARS - SUFFIX_MAX_CHARS),
        "k".repeat(CITEKEY_MAX_CHARS - SUFFIX_MAX_CHARS + 1),
    ];
    for base in bases {
        let of = stems(&[item(1, Some(&base))]);
        let base: Citekey = base.parse().expect("a key");
        for attempt in (0..2_000).chain([9_998, 99_999, 9_999_999, 999_999_998, u32::MAX]) {
            let Some(tried) = candidate(&base, attempt) else {
                continue;
            };
            let tried = tried.folded();
            let head = tried.rsplit_once('-').map_or("", |(head, _)| head);
            assert!(
                of.iter().any(|stem| *stem == tried || stem == head),
                "{tried} of {of:?}"
            );
        }
    }
    // No other paper has the own key of one shared: it is not looked for.
    assert_eq!(stems(&[shared(item(1, Some("lee2020")))]), [""; 0]);
    assert_eq!(stems(&[shared(item(1, None))]), ["kim2024graph"]);
}

#[test]
fn a_key_of_the_export_stays_reserved_only_for_a_shared_paper_past_it() {
    let found = || [true, false].map(|is_shared| ("lee2020".to_owned(), is_shared));
    let private = item(1, Some("Lee2020"));
    let past = left_out(found().to_vec(), std::slice::from_ref(&private));
    assert_eq!(past, HashSet::from(["lee2020".to_owned()]));
    assert_eq!(
        left_out(found().to_vec(), &[shared(private)]),
        HashSet::new()
    );
}
