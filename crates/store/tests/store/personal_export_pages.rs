//! A container's blocks a page at a time for the member's own download
//! (`Store::blocks_for_container_page`): a page holds as many as its number allows and,
//! past its first, only as many as weigh its budget of bytes together, so that a page of
//! bodies of up to 8 MiB each is bounded by what they weigh; and the pages hold every
//! block once, in the order they were made.

use fvoci_model::{Block, BlockType, Body, ContainerKind, new_id};
use fvoci_store::Store;
use fvoci_store::personal_export::OwnBlocks;
use serde_json::json;

use crate::common;
use crate::pages::stored;

/// A page of the wiki `wiki_id` whose body is a paragraph of `letters` letters; its
/// identifier.
async fn page_weighing(store: &Store, wiki_id: &str, user_id: &str, letters: usize) -> String {
    let mut page = Block {
        id: new_id(),
        container_id: wiki_id.to_owned(),
        block_type: BlockType::Page,
        title: format!("{letters} letters"),
        body: Some(Body::from_stored(json!({"type": "doc", "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "a".repeat(letters)}]}
        ]}))),
        ..Block::default()
    };
    store
        .insert_block(&mut page, user_id)
        .await
        .expect("the page is stored");
    page.id
}

/// A page as the test reads it: the identifiers it holds, whether it said there might be
/// more, and whether their weight cut it short.
type Page = (Vec<String>, bool, bool);

/// The pages of the wiki `wiki_id` that `user_id` wrote.
fn pages_by<'a>(wiki_id: &'a str, user_id: &'a str) -> OwnBlocks<'a> {
    OwnBlocks {
        container_id: wiki_id,
        block_type: BlockType::Page,
        written_by: user_id,
    }
}

/// Every page of the pages `user_id` wrote of the wiki `wiki_id`, read `limit` and
/// `budget` at a time.
async fn pages_of(
    store: &Store,
    (wiki_id, user_id): (&str, &str),
    limit: i64,
    budget: i64,
) -> Vec<Page> {
    let mut pages = Vec::new();
    let mut after: Option<(i64, String)> = None;
    loop {
        let page = store
            .blocks_for_container_page(
                pages_by(wiki_id, user_id),
                after.as_ref().map(|(at, id)| (*at, id.as_str())),
                limit,
                budget,
            )
            .await
            .expect("a page is read");
        after = page
            .blocks
            .last()
            .map(|last| (last.created_at, last.id.clone()));
        let ids = page.blocks.into_iter().map(|block| block.id).collect();
        pages.push((ids, page.more, page.cut));
        if !page.more {
            return pages;
        }
        assert!(pages.len() <= 10, "the pages move on: {pages:?}");
    }
}

/// How many blocks each page holds, whether it said there might be more, and whether
/// their weight cut it short.
fn shape(pages: &[Page]) -> Vec<(usize, bool, bool)> {
    pages
        .iter()
        .map(|(ids, more, cut)| (ids.len(), *more, *cut))
        .collect()
}

/// The blocks of every page, one page after the other.
fn joined(pages: &[Page]) -> Vec<String> {
    pages.iter().flat_map(|(ids, _, _)| ids.clone()).collect()
}

#[tokio::test]
async fn a_page_of_bodies_holds_what_its_budget_of_bytes_allows() {
    let test = common::setup().await;
    let user = common::user(&test, "kelly.kapoor").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    assert_eq!(
        shape(&pages_of(&test, (&wiki.id, &user), 500, i64::MAX).await),
        [(0, false, false)],
        "a wiki of no pages is one empty page"
    );
    let mut made = Vec::new();
    for _ in 0..5 {
        made.push(page_weighing(&test, &wiki.id, &user, 10_000).await);
    }

    let whole = pages_of(&test, (&wiki.id, &user), 500, i64::MAX).await;
    assert_eq!(
        shape(&whole),
        [(5, false, false)],
        "unbounded, one page holds all"
    );
    let order = joined(&whole);
    let mut stored_ids = order.clone();
    stored_ids.sort();
    made.sort();
    assert_eq!(stored_ids, made, "every page of the wiki");

    // Two bodies of 10,000 letters weigh less than 25,000 bytes together; three more.
    let weighed = pages_of(&test, (&wiki.id, &user), 500, 25_000).await;
    assert_eq!(
        shape(&weighed),
        [(2, true, true), (2, true, true), (1, false, false)],
        "a page holds what its bytes allow"
    );
    assert_eq!(joined(&weighed), order, "every block once, in order");

    // A body that weighs more than the budget is read alone, and the pages move on.
    let alone = pages_of(&test, (&wiki.id, &user), 500, 1_000).await;
    assert_eq!(
        shape(&alone),
        [
            (1, true, true),
            (1, true, true),
            (1, true, true),
            (1, true, true),
            (1, false, false)
        ],
        "a body past the budget is a page of its own"
    );
    assert_eq!(joined(&alone), order, "every block once, in order");

    let counted = pages_of(&test, (&wiki.id, &user), 2, i64::MAX).await;
    assert_eq!(
        shape(&counted),
        [(2, true, false), (2, true, false), (1, false, false)],
        "a page holds what its number allows"
    );
    assert_eq!(joined(&counted), order, "every block once, in order");
    test.teardown().await;
}

/// How many rows the plan's nodes read and let go for what their filters ask: the
/// numbers of its lines `Rows Removed by Filter: N`.
fn removed_by_filters(plan: &[String]) -> Vec<u64> {
    plan.iter()
        .filter_map(|line| line.split("Rows Removed by Filter: ").nth(1))
        .map(|count| count.trim().parse().expect("a count of rows"))
        .collect()
}

/// A page past the first starts where the page before it ended: the index on
/// `(container_id, type, created_at, id)` is read from that block on, as a range, and no
/// row of the pages before it is read and let go. Asked as `created_at > t OR
/// (created_at = t AND id > i)`, the scan read every row of the container from its first
/// and dropped those of the pages before, page after page.
#[tokio::test]
async fn a_page_reads_no_row_of_the_pages_before_it() {
    let test = common::setup().await;
    let user = common::user(&test, "kelly.kapoor").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    for _ in 0..300 {
        page_weighing(&test, &wiki.id, &user, 10).await;
    }
    let read = pages_of(&test, (&wiki.id, &user), 250, i64::MAX).await;
    let last = read[0].0.last().expect("a page of 250");
    let blocks = test
        .blocks_for_container_page(pages_by(&wiki.id, &user), None, 250, i64::MAX)
        .await
        .expect("the first page")
        .blocks;
    let at = blocks
        .iter()
        .find(|block| &block.id == last)
        .expect("its last block")
        .created_at;

    let plan = test
        .plan_of_a_block_page(pages_by(&wiki.id, &user), (at, last), 16)
        .await
        .expect("the plan");
    assert!(
        plan.iter()
            .any(|line| line.contains("blocks_container_type_created_at_idx")),
        "the page is read through the index: {plan:#?}"
    );
    assert!(
        removed_by_filters(&plan)
            .iter()
            .all(|removed| *removed == 0),
        "no row of the pages before is read: {plan:#?}"
    );
    test.teardown().await;
}
