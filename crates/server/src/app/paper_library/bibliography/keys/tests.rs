use std::collections::BTreeMap;

use fvoci_model::dav::library_item::LibraryAuthor;
use fvoci_model::paper::IngestStatus;

use super::*;

const WORKSPACE: &str = "00000000-0000-0000-0000-0000000000aa";
const READER: &str = "00000000-0000-0000-0000-000000000002";
const OTHER: &str = "00000000-0000-0000-0000-000000000001";

/// The `number`-th item of the reader, private, made `number` ms after the first.
fn item(number: usize, citekey: Option<&str>) -> VisibleLibraryItemRow {
    let made = i64::try_from(number).expect("few items");
    VisibleLibraryItemRow {
        item: LibraryItem {
            org_id: WORKSPACE.to_owned(),
            owner_id: READER.to_owned(),
            library_id: "users/1".parse().expect("a library"),
            item_key: format!("{number:08}").parse().expect("an item key"),
            visibility: LibraryVisibility::Owner,
            title: Some(format!("Graph {number}")),
            authors: Some(vec![LibraryAuthor {
                family: Some("Kim".to_owned()),
                given: None,
                literal: None,
            }]),
            year: Some(2024),
            doi: None,
            venue: None,
            citekey: citekey.map(str::to_owned),
            dav_node_id: None,
            created_at: made,
            updated_at: made,
        },
        file_name: None,
        ingest_status: IngestStatus::None,
        skip_reason: None,
        page_count: 0,
        piece_kind: None,
    }
}

/// `row` as another member's, shared in the workspace.
fn shared(mut row: VisibleLibraryItemRow) -> VisibleLibraryItemRow {
    row.item.owner_id = OTHER.to_owned();
    row.item.visibility = LibraryVisibility::Workspace(WORKSPACE.to_owned());
    row
}

/// The key of each of `rows` by its item key, all of them different in any case.
fn keyed(rows: &[VisibleLibraryItemRow]) -> BTreeMap<String, String> {
    let keys = entry_keys(rows);
    assert_eq!(keys.len(), rows.len());
    let folds: HashSet<String> = keys.iter().map(Citekey::folded).collect();
    assert_eq!(folds.len(), keys.len(), "no two entries of one key");
    rows.iter()
        .zip(keys)
        .map(|(row, key)| {
            (
                row.item.item_key.as_str().to_owned(),
                key.as_str().to_owned(),
            )
        })
        .collect()
}

/// `rows` in every order asked of a mapping that is to be the same: as they are, turned
/// round, and dealt out by steps that share no factor with their number.
fn in_other_orders(rows: &[VisibleLibraryItemRow]) -> [Vec<VisibleLibraryItemRow>; 2] {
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
    twin.item.created_at = 1;
    let tied = [item(1, None), twin, shared(item(1, None))];
    let keys = entry_keys(&tied);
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
    assert_eq!(entry_keys(&[]), []);
}
