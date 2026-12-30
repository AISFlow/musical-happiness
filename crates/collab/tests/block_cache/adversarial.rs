//! Updates no honest client sends: random ones off the wire, and a format item at the
//! root, put there or exposed by a delete or a repair. The incremental take agrees with
//! the take from scratch on each, and none goes past the cache.

use fvoci_collab::{BodyDoc, from_state};
use yrs::{Doc, ReadTxn as _, Transact as _};

use super::support::random::Random;
use super::support::wire::{Change, Content, Parent, Update, value};
use super::support::{ROOMY, body_of, random};
use super::{Held, insert_rich_block, mutate_existing_block, peer_edit};

fn random_adversarial_update(
    state: &[u8],
    doc_now: &Doc,
    rng: &mut Random,
    step: usize,
) -> Vec<u8> {
    let client = 1 + u64::try_from(rng.below(6)).expect("fits");
    let clock = u64::from(
        doc_now
            .transact()
            .state_vector()
            .get(&yrs::ClientID::new(client)),
    );
    let under_body = |content: Content| {
        Update::of(client, clock, vec![Change::under(Parent::body(), content)]).bytes()
    };
    match rng.below(10) {
        0 => {
            let tag = if rng.chance(2) {
                "paragraph"
            } else {
                "bogus-node"
            };
            under_body(Content::element(tag))
        }
        1 => under_body(Content::xml_text()),
        2 => under_body(Content::values(vec![value::whole(7)])),
        3 => under_body(Content::Format(b"bold".to_vec(), b"true".to_vec())),
        4 => under_body(match rng.below(3) {
            0 => Content::Binary(vec![1, 2, 3]),
            1 => Content::Embed(b"{}".to_vec()),
            _ => Content::Text(b"stray".to_vec()),
        }),
        5 => under_body(Content::Type(*rng.pick(&[0_u8, 1, 2, 4]), None)),
        6 => {
            let sv = doc_now.transact().state_vector();
            let entries: Vec<(u64, u32)> = sv.iter().map(|(c, k)| (c.get(), *k)).collect();
            let (del_client, del_end) = *rng.pick(&entries);
            let start = u64::from(del_end).min(u64::try_from(rng.below(10)).expect("fits"));
            let len = 1 + u64::try_from(rng.below(4)).expect("fits");
            Update {
                runs: Vec::new(),
                deleted: vec![(del_client, vec![(start, len)])],
            }
            .bytes()
        }
        7 | 8 => peer_edit(state, 50 + client, |txn, root| {
            mutate_existing_block(txn, root, rng, step);
        }),
        _ => {
            let mut raw = peer_edit(state, 70 + client, |txn, root| {
                insert_rich_block(txn, root, 0, rng.below(12), step);
            });
            if rng.chance(2) && !raw.is_empty() {
                let at = rng.below(raw.len());
                raw[at] ^= 0x55;
            }
            raw
        }
    }
}

/// Adversarial fuzz test: drives raw malformed/crafted wire updates (partial overlaps,
/// out-of-order deletes, stray root values, non-countable `Format`, `Binary`, `Embed`,
/// `Text`, non-element shared types, unknown types, repairs, multi-client merges)
/// through BOTH `BodyDoc::take_in_place` and full `take_update`, asserting 100% agreement.
#[test]
fn adversarial_wire_updates_agree_between_incremental_and_scratch_take() {
    for seed in 1..=80_u64 {
        let mut rng = Random::new(seed * 1_000_003 + 7);
        let init = body_of(&random::document(&mut rng));
        let mut held = Held::open(BodyDoc::from_body(Some(&init)).state());

        for step in 0..12_usize {
            let doc_now: Doc = from_state(&held.state, &ROOMY).expect("ref").doc;
            let update = random_adversarial_update(&held.state, &doc_now, &mut rng, step);
            held.step(
                &update,
                &ROOMY,
                &format!("adversarial seed {seed} step {step}"),
            );
        }
    }
}

/// Regression for non-countable `ItemContent::Format` at root (scenarios a & b):
/// (a) prepending `Format` before an existing block,
/// (b) `Format` in an empty root followed by appending a valid block.
#[test]
fn format_item_at_root_prepend_and_append_cannot_bypass_cache() {
    let format_bold = || Content::Format(b"bold".to_vec(), b"true".to_vec());

    // (a) Prepend `Format("bold", "true")` before an existing block (lower client ID).
    let base_a = Update::of(
        10,
        0,
        vec![Change::under(Parent::body(), Content::element("paragraph"))],
    )
    .bytes();
    let state_a = BodyDoc::from_state(&base_a, &ROOMY)
        .expect("open a")
        .state
        .expect("from_state encodes");
    let mut held_a = Held::open(state_a);
    let prepend_fmt = Update::of(1, 0, vec![Change::under(Parent::body(), format_bold())]).bytes();
    assert!(
        held_a.scratch_take(&prepend_fmt).is_err(),
        "(a) scratch take_update refuses leading Format at root"
    );
    held_a.step(&prepend_fmt, &ROOMY, "(a) prepend Format before block");

    // (b) Empty root + Format (valid: root.len() == 0), then append valid block after it.
    let mut held_b = Held::of(BodyDoc::new());
    let fmt_only = Update::of(1, 0, vec![Change::under(Parent::body(), format_bold())]).bytes();
    held_b.step(&fmt_only, &ROOMY, "(b1) Format alone in empty root");
    let after_fmt = Update::of(
        10,
        0,
        vec![Change::after((1, 0), Content::element("paragraph"))],
    )
    .bytes();
    assert!(
        held_b.scratch_take(&after_fmt).is_err(),
        "(b2) scratch take_update refuses block after leading Format"
    );
    held_b.step(
        &after_fmt,
        &ROOMY,
        "(b2) append block after Format in empty root",
    );
}

/// Regression for non-countable `ItemContent::Format` at root (scenarios c & d):
/// (c) deleting the first block of `[Block1, Format, Block2]` to expose `Format` at start,
/// (d) repairing `[InvalidBlock, Format, ValidBlock]` so deleting `InvalidBlock` exposes
///     `Format` at start (`refresh_cache_after_repair` + `BodyDoc::from_state`).
#[test]
fn format_item_at_root_exposed_by_delete_or_repair_cannot_bypass_cache() {
    let format_bold = || Content::Format(b"bold".to_vec(), b"true".to_vec());

    // (c) Valid `[Block1, Format, Block2]` then delete Block1, exposing Format at start.
    let base_c = Update::of(
        10,
        0,
        vec![
            Change::under(Parent::body(), Content::element("paragraph")),
            Change::after((10, 0), format_bold()),
            Change::after((10, 1), Content::element("horizontalRule")),
        ],
    )
    .bytes();
    let opened_c = BodyDoc::from_state(&base_c, &ROOMY).expect("(c) valid initial doc");
    let mut held_c = Held::opened(opened_c);
    let del_first = Update {
        runs: Vec::new(),
        deleted: vec![(10, vec![(0, 1)])],
    }
    .bytes();
    assert!(
        held_c.scratch_take(&del_first).is_err(),
        "(c) scratch take_update refuses deleting Block1 to expose Format"
    );
    held_c.step(
        &del_first,
        &ROOMY,
        "(c) delete Block1 exposing Format at root.start",
    );

    // (d) `[InvalidBlock, Format, ValidBlock]` repaired via `BodyDoc::from_state` AND via
    //     `BodyDoc::take_in_place`: deleting `InvalidBlock` exposes `Format` at root.start,
    //     so both must refuse identically to scratch `from_state` / `take_update`.
    let raw_d = Update::of(
        10,
        0,
        vec![
            Change::under(Parent::body(), Content::element("unknown-block")),
            Change::after((10, 0), format_bold()),
            Change::after((10, 1), Content::element("horizontalRule")),
        ],
    )
    .bytes();
    let ref_open_d = from_state(&raw_d, &ROOMY).expect_err("(d) scratch from_state refuses");
    let got_open_d = BodyDoc::from_state(&raw_d, &ROOMY).expect_err("(d) BodyDoc refuses");
    assert_eq!(got_open_d, ref_open_d, "(d) from_state error matches");

    let mut held_d = Held::of(BodyDoc::new());
    held_d.step(
        &raw_d,
        &ROOMY,
        "(d) take_in_place repair exposing Format at root.start",
    );
}
