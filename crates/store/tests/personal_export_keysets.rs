//! The keysets of the member's own download keep every digit of the time a row was
//! made: a container or a block written finer than a millisecond (by SQL, by a default
//! of the database) comes once in the walk, in its place, however small the pages.

#![expect(
    clippy::disallowed_methods,
    reason = "the test writes rows by SQL, as a statement of the database's own would"
)]

#[expect(
    dead_code,
    reason = "the existing store harness is shared with other suites"
)]
#[path = "store/common.rs"]
mod common;

use fvoci_model::{Block, BlockType, Container, ContainerKind, ContainerKinds, new_id};
use fvoci_store::personal_export::{MadeAt, OwnBlocks};

/// When each of the six rows of a test is made: four in 2026 (two within one
/// millisecond, a quarter and three quarters into it) and two in 2300 (past 2^53
/// microseconds since 1970, where `float8` interval arithmetic loses microsecond digits).
const MOMENTS: [&str; 6] = [
    "TIMESTAMPTZ '2026-12-09 08:00:00.000000+00'",
    "TIMESTAMPTZ '2026-12-09 08:00:00.005250+00'",
    "TIMESTAMPTZ '2026-12-09 08:00:00.005750+00'",
    "TIMESTAMPTZ '2026-12-09 08:00:00.009000+00'",
    "TIMESTAMPTZ '2300-01-01 00:00:00.005250+00'",
    "TIMESTAMPTZ '2300-01-01 00:00:00.005750+00'",
];

/// Every id the pages of `limit` give, page by page, read by `read` after the cursor of
/// the page before; at most ten pages.
async fn walked(
    limit: i64,
    mut read: impl AsyncFnMut(Option<MadeAt>) -> (Vec<String>, Option<MadeAt>),
) -> Vec<String> {
    let mut ids = Vec::new();
    let mut after = None;
    for _ in 0..10 {
        let (page, next) = read(after).await;
        let full = usize::try_from(limit).is_ok_and(|limit| page.len() == limit);
        ids.extend(page);
        if !full {
            return ids;
        }
        after = next;
    }
    panic!("the pages move on: {ids:?}");
}

#[tokio::test]
async fn a_container_made_finer_than_a_millisecond_comes_once_in_its_place() {
    let test = common::setup().await;
    let user = common::user(&test, "kelly.kapoor").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let made: Vec<String> = MOMENTS.iter().map(|_| new_id()).collect();
    for (id, at) in made.iter().zip(MOMENTS) {
        test.system()
            .execute_unchecked(&format!(
                "INSERT INTO containers (id, workspace_id, org_id, created_by, modified_by, \
                 title, description, icon, show_description, is_template, properties, \
                 card_properties, created_at, updated_at, kind) \
                 SELECT '{id}', w.id, w.org_id, '{user}', '{user}', 'Made by SQL', '', '', \
                 false, false, '{{}}', '[]', {at}, {at}, 'wiki' \
                 FROM workspaces AS w WHERE w.id = '{workspace}'",
            ))
            .await
            .expect("the container is written by SQL");
    }

    for limit in [1, 2, 500] {
        let ids = walked(limit, async |after| {
            let page = test
                .own_record_containers_page(
                    (&user, &workspace),
                    ContainerKinds::EVERY,
                    after.as_ref(),
                    limit,
                )
                .await
                .expect("a page is read");
            let next = page.last().map(|last| last.made.clone());
            (
                page.into_iter().map(|container| container.id).collect(),
                next,
            )
        })
        .await;
        assert_eq!(ids, made, "each once, in the order made, {limit} a page");
    }
    test.teardown().await;
}

#[tokio::test]
async fn a_block_made_finer_than_a_millisecond_comes_once_in_its_place() {
    let test = common::setup().await;
    let user = common::user(&test, "kelly.kapoor").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace.clone(),
        kind: ContainerKind::Wiki,
        title: "Wiki".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user)
        .await
        .expect("the wiki is stored");
    let mut made = Vec::new();
    for (index, at) in MOMENTS.iter().enumerate() {
        let mut page = Block {
            id: new_id(),
            container_id: wiki.id.clone(),
            block_type: BlockType::Page,
            title: format!("Made at {index}"),
            ..Block::default()
        };
        test.insert_block(&mut page, &user)
            .await
            .expect("the page is stored");
        test.system()
            .execute_unchecked(&format!(
                "UPDATE blocks SET created_at = {at} WHERE id = '{}'",
                page.id
            ))
            .await
            .expect("its time is written by SQL");
        made.push(page.id);
    }
    let pages = OwnBlocks {
        container_id: &wiki.id,
        block_type: BlockType::Page,
        written_by: &user,
    };

    for limit in [1, 2, 500] {
        let ids = walked(limit, async |after| {
            let page = test
                .blocks_for_container_page(pages, after.as_ref(), limit, i64::MAX)
                .await
                .expect("a page is read");
            let next = page.blocks.last().and_then(|last| page.made_at(last));
            (
                page.blocks.into_iter().map(|block| block.id).collect(),
                next,
            )
        })
        .await;
        assert_eq!(ids, made, "each once, in the order made, {limit} a page");
    }
    test.teardown().await;
}
