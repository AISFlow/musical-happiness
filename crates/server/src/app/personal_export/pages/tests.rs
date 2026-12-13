use super::{BLOCK_EXPORT_PAGE_SIZE, Block, BlockPage, FIRST_LOOK, Weighed, next_look, within};

/// How many bodies the pages weigh to read `blocks` blocks of which a page keeps
/// `fit` at most for their weight.
fn weighed(blocks: i64, fit: i64) -> i64 {
    let (mut left, mut look, mut weighed) = (blocks, FIRST_LOOK, 0);
    while left > 0 {
        let looked = look.min(left);
        let kept = looked.min(fit);
        weighed += looked;
        left -= kept;
        let verdict = if kept < looked {
            Weighed::Cut {
                kept: usize::try_from(kept).expect("a count"),
            }
        } else {
            Weighed::Fit
        };
        look = next_look(look, verdict);
    }
    weighed
}

#[test]
fn heavy_bodies_are_weighed_a_few_at_a_time() {
    assert_eq!(
        next_look(16, Weighed::Cut { kept: 1 }),
        2,
        "twice what was kept"
    );
    assert_eq!(
        next_look(2, Weighed::Cut { kept: 1 }),
        2,
        "and no fewer than that"
    );
    assert_eq!(next_look(200, Weighed::Cut { kept: 60 }), 120);
    assert!(
        weighed(200, 1) <= FIRST_LOOK + 2 * 200,
        "200 bodies of which one fits a page weigh {} in all",
        weighed(200, 1)
    );
    assert!(weighed(1_000, 3) <= FIRST_LOOK + 3 * 1_000);
}

/// A block of the identifier `id`, with the body text `text`.
fn block(id: &str, text: &str) -> Block {
    Block {
        id: id.to_owned(),
        title: text.to_owned(),
        ..Block::default()
    }
}

#[test]
fn a_page_read_again_keeps_to_the_blocks_whose_typing_was_stored() {
    let first = BlockPage {
        blocks: vec![block("a", "before")],
        more: false,
        cut: true,
        ..BlockPage::default()
    };
    let again = BlockPage {
        blocks: vec![block("a", "stored"), block("b", "never stored")],
        more: false,
        cut: false,
        ..BlockPage::default()
    };
    let page = within(&first, again);
    assert_eq!(page.blocks, vec![block("a", "stored")], "as stored now");
    assert!(page.more, "the block past it is read on the next page");

    let again = BlockPage {
        blocks: vec![block("a", "stored")],
        more: false,
        cut: false,
        ..BlockPage::default()
    };
    assert!(!within(&first, again).more, "nothing past it");

    let again = BlockPage {
        blocks: vec![block("b", "never stored")],
        more: false,
        cut: false,
        ..BlockPage::default()
    };
    let page = within(&first, again);
    assert!(
        page.blocks.is_empty() && page.more,
        "the first read's blocks went: none of the page, and more to read"
    );
}

#[test]
fn light_bodies_are_read_as_many_as_a_page_holds() {
    assert_eq!(next_look(16, Weighed::Fit), 32, "twice as many");
    assert_eq!(
        next_look(BLOCK_EXPORT_PAGE_SIZE, Weighed::Fit),
        BLOCK_EXPORT_PAGE_SIZE,
        "up to a page"
    );
    assert_eq!(weighed(40_000, i64::MAX), 40_000, "each block weighed once");
}
