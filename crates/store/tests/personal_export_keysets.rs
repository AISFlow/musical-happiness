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

use fvoci_model::{
    Block, BlockType, Body, Container, ContainerKind, ContainerKinds, NewUnitNote, UnitNoteKind,
    new_id,
};
use fvoci_store::personal_export::{MadeAt, OwnBlocks, TrashedAt};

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

/// Trashing or restoring a course between pages of a single-pass course-record walk never
/// duplicates or omits any row: each row appears once, flagged according to its state
/// when its page was read.
#[tokio::test]
async fn single_pass_course_records_never_duplicate_or_omit_across_trash_transitions() {
    let test = common::setup().await;
    let user = common::user(&test, "course.walker").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut course = Container {
        id: new_id(),
        workspace_id: workspace.clone(),
        kind: ContainerKind::Course,
        title: "Algorithms".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut course, &user)
        .await
        .expect("course created");
    let mut unit = Block {
        id: new_id(),
        container_id: course.id.clone(),
        block_type: BlockType::Unit,
        title: "Graphs".to_owned(),
        ..Block::default()
    };
    test.insert_block(&mut unit, &user)
        .await
        .expect("unit created");
    let mut note_ids = Vec::new();
    for i in 0..4 {
        let note = test
            .create_unit_note(
                &course.id,
                &unit.id,
                &user,
                &NewUnitNote {
                    kind: UnitNoteKind::Question,
                    content: format!("Note {i}"),
                },
            )
            .await
            .expect("unit note created");
        note_ids.push(note.id);
    }
    note_ids.sort();

    // Live -> Trash mid-walk.
    let page1 = test
        .export_user_unit_notes_page(&user, None, 2)
        .await
        .expect("page 1 live");
    assert_eq!(page1.len(), 2);
    assert!(page1.iter().all(|row| !row.in_trash), "{page1:?}");
    let cursor = page1.last().expect("cursor").id.clone();

    test.delete_container(&course.id, &user)
        .await
        .expect("trashed mid-walk");
    let page2 = test
        .export_user_unit_notes_page(&user, Some(&cursor), 2)
        .await
        .expect("page 2 trashed");
    assert_eq!(page2.len(), 2);
    assert!(page2.iter().all(|row| row.in_trash), "{page2:?}");
    let seen: Vec<String> = page1.into_iter().chain(page2).map(|row| row.id).collect();
    assert_eq!(seen, note_ids, "live -> trash must emit each row once");

    // Trash -> Live mid-walk.
    let page1 = test
        .export_user_unit_notes_page(&user, None, 2)
        .await
        .expect("page 1 trashed");
    assert_eq!(page1.len(), 2);
    assert!(page1.iter().all(|row| row.in_trash), "{page1:?}");
    let cursor = page1.last().expect("cursor").id.clone();

    test.undelete_container(&course.id, &user)
        .await
        .expect("restored mid-walk");
    let page2 = test
        .export_user_unit_notes_page(&user, Some(&cursor), 2)
        .await
        .expect("page 2 live");
    assert_eq!(page2.len(), 2);
    assert!(page2.iter().all(|row| !row.in_trash), "{page2:?}");
    let seen: Vec<String> = page1.into_iter().chain(page2).map(|row| row.id).collect();
    assert_eq!(seen, note_ids, "trash -> live must emit each row once");

    test.teardown().await;
}

/// `own_trashed_blocks_page` sets `cut: true` when the byte budget trims the lookahead
/// window and `cut: false` when the window fits, paging cleanly through all trashed blocks.
#[tokio::test]
async fn own_trashed_blocks_page_reports_byte_cuts_for_adaptive_lookahead() {
    let test = common::setup().await;
    let user = common::user(&test, "trash.pager").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace.clone(),
        kind: ContainerKind::Wiki,
        title: "Paged Wiki".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user)
        .await
        .expect("wiki created");
    let payload = "x".repeat(900);
    let mut expected = Vec::new();
    for i in 0..4 {
        let mut page = Block {
            id: new_id(),
            container_id: wiki.id.clone(),
            block_type: BlockType::Page,
            title: format!("Large trashed page {i}"),
            body: Some(Body::from_stored(serde_json::json!({"text": payload}))),
            ..Block::default()
        };
        test.insert_block(&mut page, &user)
            .await
            .expect("page inserted");
        test.delete_block(&page.id, &user)
            .await
            .expect("page trashed");
        expected.push(page.id);
    }
    expected.sort();

    let own = OwnBlocks {
        container_id: &wiki.id,
        block_type: BlockType::Page,
        written_by: &user,
    };

    // Tight budget forces a byte cut on a 4-row lookahead window in (deleted_at DESC, id ASC) order.
    let mut collected = Vec::new();
    let mut after: Option<TrashedAt> = None;
    let mut saw_cut = false;
    for _ in 0..10 {
        let page = test
            .own_trashed_blocks_page(own, after.as_ref(), 4, 1_500)
            .await
            .expect("trashed page read");
        if page.cut {
            saw_cut = true;
            assert!(page.more, "a cut page must report more");
            assert!(page.blocks.len() < 4, "cut page must hold fewer than limit");
        }
        let last = page
            .blocks
            .last()
            .map(fvoci_store::personal_export::TrashedBlock::cursor);
        collected.extend(page.blocks.into_iter().map(|b| b.block.id));
        if !page.more {
            break;
        }
        after = last;
    }
    assert!(saw_cut, "expected at least one byte-cut page");
    collected.sort();
    assert_eq!(collected, expected, "every trashed block emitted once");

    // Unbounded budget fits all 4 rows without cutting.
    let whole = test
        .own_trashed_blocks_page(own, None, 10, i64::MAX)
        .await
        .expect("whole trashed page read");
    assert!(!whole.cut, "fitting page must not report cut");
    assert!(!whole.more, "fitting page below limit must not report more");
    assert_eq!(whole.blocks.len(), 4);

    test.teardown().await;
}

/// Counts `Rows Removed by Filter: N` lines in an `EXPLAIN (ANALYZE, BUFFERS)` plan.
fn removed_by_filters(plan: &[String]) -> Vec<u64> {
    plan.iter()
        .filter_map(|line| line.split("Rows Removed by Filter: ").nth(1))
        .map(|count| count.trim().parse().expect("a count of rows"))
        .collect()
}

/// `own_trashed_blocks_page` keeps microsecond precision on `deleted_at` across 2026 and
/// 2300 in `(deleted_at DESC, id ASC)` order for any page size.
#[tokio::test]
async fn trashed_blocks_made_finer_than_a_millisecond_come_once_in_index_order() {
    let test = common::setup().await;
    let user = common::user(&test, "trash.subms").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace.clone(),
        kind: ContainerKind::Wiki,
        title: "Indexed Trash Wiki".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user)
        .await
        .expect("wiki created");

    let mut sub_ms = Vec::new();
    for (index, at) in MOMENTS.iter().enumerate() {
        let mut page = Block {
            id: new_id(),
            container_id: wiki.id.clone(),
            block_type: BlockType::Page,
            title: format!("Trashed sub-ms {index}"),
            ..Block::default()
        };
        test.insert_block(&mut page, &user)
            .await
            .expect("page inserted");
        test.delete_block(&page.id, &user)
            .await
            .expect("page trashed");
        test.system()
            .execute_unchecked(&format!(
                "UPDATE deleted_blocks SET deleted_at = {at} WHERE id = '{}'",
                page.id
            ))
            .await
            .expect("deleted_at updated");
        sub_ms.push(page.id);
    }
    sub_ms.reverse();
    let own = OwnBlocks {
        container_id: &wiki.id,
        block_type: BlockType::Page,
        written_by: &user,
    };
    for limit in [1, 2, 500] {
        let mut ids = Vec::new();
        let mut after: Option<TrashedAt> = None;
        for _ in 0..10 {
            let page = test
                .own_trashed_blocks_page(own, after.as_ref(), limit, i64::MAX)
                .await
                .expect("trashed page read");
            let next = page
                .blocks
                .last()
                .map(fvoci_store::personal_export::TrashedBlock::cursor);
            ids.extend(page.blocks.into_iter().map(|b| b.block.id));
            if !page.more {
                break;
            }
            after = next;
        }
        assert_eq!(ids, sub_ms, "exact deleted_at DESC order for limit {limit}");
    }
    test.teardown().await;
}

/// Extracts the `actual ... rows=N` count from every plan line matching `needle`.
fn actual_rows_for(plan: &[String], needle: &str) -> Vec<u64> {
    plan.iter()
        .filter(|line| line.contains(needle))
        .filter_map(|line| {
            let after_actual = line.split("actual ").nth(1)?;
            let rows = after_actual.split("rows=").nth(1)?;
            let num = rows.split([' ', ')']).next()?;
            num.split('.').next()?.parse::<u64>().ok()
        })
        .collect()
}

/// EXPLAIN-as-server-role (`fvoci`) over 250 trashed rows sharing one `deleted_at`
/// (matching `delete_container` batches) proves cursor pages seek directly through
/// `deleted_blocks_container_type_deleted_at_idx`, bound every index scan to `limit`,
/// perform no full-container sort, and scan/discard zero earlier rows.
#[tokio::test]
async fn trashed_blocks_page_scans_index_without_sorting_or_rescanning() {
    let test = common::setup().await;
    let user = common::user(&test, "trash.planner").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut batch_wiki = Container {
        id: new_id(),
        workspace_id: workspace.clone(),
        kind: ContainerKind::Wiki,
        title: "Batch Trash Wiki".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut batch_wiki, &user)
        .await
        .expect("batch wiki created");
    for index in 0..250 {
        let mut page = Block {
            id: new_id(),
            container_id: batch_wiki.id.clone(),
            block_type: BlockType::Page,
            title: format!("Batch page {index}"),
            ..Block::default()
        };
        test.insert_block(&mut page, &user)
            .await
            .expect("batch page inserted");
    }
    test.delete_container(&batch_wiki.id, &user)
        .await
        .expect("batch wiki trashed");
    let batch_own = OwnBlocks {
        container_id: &batch_wiki.id,
        block_type: BlockType::Page,
        written_by: &user,
    };
    let first = test
        .own_trashed_blocks_page(batch_own, None, 200, i64::MAX)
        .await
        .expect("first batch page");
    let cursor = first.blocks.last().expect("200th block").cursor();
    let plan = test
        .plan_of_a_trashed_block_page(batch_own, &cursor, 16)
        .await
        .expect("trashed block page plan");
    let scan_rows = actual_rows_for(&plan, "deleted_blocks_container_type_deleted_at_idx");
    assert!(
        !scan_rows.is_empty(),
        "must scan through deleted_blocks_container_type_deleted_at_idx: {plan:#?}"
    );
    assert!(
        scan_rows.iter().all(|rows| *rows <= 16),
        "index scans must stop at limit (16), never scanning all 50 remaining or 250 total rows: {scan_rows:?}\n{plan:#?}"
    );
    assert!(
        actual_rows_for(&plan, "->  Sort")
            .iter()
            .all(|rows| *rows <= 16),
        "must never sort more than the limited page: {plan:#?}"
    );
    assert!(
        removed_by_filters(&plan)
            .iter()
            .all(|removed| *removed == 0),
        "must not scan and discard rows from earlier pages: {plan:#?}"
    );
    test.teardown().await;
}
