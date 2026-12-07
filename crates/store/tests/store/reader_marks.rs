//! The marks of the reader in the store: a highlight changed by its author alone and
//! its FSRS card made once, the bounds of a workspace and of an item, account erasure
//! and the removal of a workspace.

use fvoci_model::reader::{FeedRead, HighlightChange, HighlightColor};
use fvoci_store::StoreError;

use crate::common;
use crate::reader::{T0, card_of, clip, fetched, marked, page, seed_tenancy};

#[tokio::test]
async fn a_highlight_is_its_authors_and_its_card_is_made_once() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let ws = test.workspace_id.as_str();
    let item = clip(&test, &alice, &page("https://h.example/", "page"), T0).await;
    let mine = test
        .add_reader_highlight((ws, &item, &alice), &marked(4, 8), T0)
        .await
        .expect("marked");
    assert!(mine.mine);

    let ids = (ws, item.as_str(), mine.id.as_str());
    let card = card_of(&item, &mine.id);
    let (one, two) = tokio::join!(
        test.make_reader_highlight_card(ids, &alice, &card, T0),
        test.make_reader_highlight_card(ids, &alice, &card, T0),
    );
    let (one, two) = (one.expect("made"), two.expect("made"));
    assert_eq!(
        one.card.id, two.card.id,
        "one card, however often asked for"
    );
    assert!(one.created != two.created, "made by one of them");
    assert_eq!(
        one.highlight.fsrs_card_id.as_deref(),
        Some(one.card.id.as_str())
    );

    let seen = test
        .reader_highlight(ids, &bob)
        .await
        .expect("seen by the workspace");
    assert!(!seen.mine);
    assert_eq!(seen.fsrs_card_id, None, "the card is its author's alone");
    let change = HighlightChange {
        note: Some("mine".to_owned()),
        color: Some(HighlightColor::Pink),
    };
    let refused = test
        .patch_reader_highlight(ids, &bob, &change, T0)
        .await
        .expect_err("not his");
    assert!(refused.is_not_found(), "{refused:?}");
    let refused = test
        .delete_reader_highlight(ids, &bob)
        .await
        .expect_err("not his");
    assert!(refused.is_not_found(), "{refused:?}");
    let refused = test
        .make_reader_highlight_card(ids, &bob, &card, T0)
        .await
        .expect_err("not his");
    assert!(refused.is_not_found(), "{refused:?}");
    let changed = test
        .patch_reader_highlight(ids, &alice, &change, T0 + 1)
        .await
        .expect("changed");
    assert_eq!(
        (changed.note.as_str(), changed.color),
        ("mine", HighlightColor::Pink)
    );

    let detail = test.reader_item(ws, &item, &alice).await.expect("read");
    assert_eq!(detail.highlights.len(), 1);
    assert_eq!(detail.item.highlight_count, 1);
    assert_eq!(
        test.reader_item_title(ws, &item)
            .await
            .expect("read")
            .as_deref(),
        Some("page")
    );
    test.delete_reader_highlight(ids, &alice)
        .await
        .expect("deleted");
    assert_eq!(
        test.count_rows("fsrs_cards").await.expect("counted"),
        1,
        "the card stays"
    );
    test.teardown().await;
}

#[tokio::test]
async fn the_bounds_of_a_workspace_hold() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let (ws, org) = (test.workspace_id.as_str(), test.org_id.as_str());
    let fill = |table: &str, columns: &str, select: &str, rows: u32| {
        format!(
            "INSERT INTO {table} (id, org_id, workspace_id, {columns}) SELECT gen_random_uuid(), '{org}', '{ws}', {select} FROM generate_series(1, {rows}) AS g"
        )
    };
    let system = test.system();
    let feeds = fill(
        "reader_feeds",
        "feed_url, created_at, updated_at",
        "'https://fill.example/' || g, now(), now()",
        199,
    );
    system.execute_unchecked(&feeds).await.expect("filled");
    let one = |n: u32| format!("https://feed.example/{n}");
    test.subscribe_reader_feed((ws, &alice), (&one(1), ""), (&fetched("f"), &[]), T0)
        .await
        .expect("the 200th");
    let over = test
        .subscribe_reader_feed((ws, &alice), (&one(2), ""), (&fetched("f"), &[]), T0)
        .await;
    assert!(matches!(over, Err(StoreError::Refused(_))), "{over:?}");

    let items = fill(
        "reader_items",
        "source_kind, url, title, created_at, updated_at",
        "'clip', 'https://fill.example/' || g, 't', now(), now()",
        19_999,
    );
    system.execute_unchecked(&items).await.expect("filled");
    let item = clip(&test, &alice, &page("https://last.example/", "last"), T0).await;
    let over = test
        .save_reader_clip((ws, &alice), &page("https://over.example/", "over"), T0)
        .await;
    assert!(matches!(over, Err(StoreError::Refused(_))), "{over:?}");
    let feed = test
        .reader_feed_at(ws, &one(1))
        .await
        .expect("read")
        .expect("there");
    let read = FeedRead::Fetched(fetched("f"), vec![page("https://feed.example/e", "e")]);
    let (feed, added) = test
        .finish_reader_feed_refresh((ws, &feed.id), &read, T0)
        .await
        .expect("written");
    assert_eq!((added, feed.last_error.as_str()), (0, "item_limit"));

    let highlights = format!(
        "INSERT INTO reader_highlights (id, org_id, workspace_id, item_id, created_by, quote_text, start_offset, end_offset, created_at, updated_at) SELECT gen_random_uuid(), '{org}', '{ws}', '{item}', '{alice}', 'q', g, g + 1, now(), now() FROM generate_series(1, 499) AS g"
    );
    system.execute_unchecked(&highlights).await.expect("filled");
    test.add_reader_highlight((ws, &item, &alice), &marked(0, 1), T0)
        .await
        .expect("the 500th");
    let over = test
        .add_reader_highlight((ws, &item, &alice), &marked(0, 1), T0)
        .await;
    assert!(matches!(over, Err(StoreError::Refused(_))), "{over:?}");
    test.teardown().await;
}

#[tokio::test]
async fn erasure_takes_the_highlights_and_a_workspace_takes_all() {
    let test = common::setup().await;
    // The first account runs the organization, and another than the one erased.
    crate::account_erasure::founder(&test).await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    seed_tenancy(&test, &test.workspace_id, &alice).await;
    seed_tenancy(&test, &test.workspace_id, &bob).await;
    assert_eq!(
        test.count_rows("reader_highlights").await.expect("counted"),
        2
    );

    crate::account_erasure::erase(&test, &alice, fvoci_store::Erasing::AtOnce, T0).await;
    let left = test
        .texts_unchecked("SELECT CAST(created_by AS TEXT) FROM reader_highlights")
        .await
        .expect("read");
    assert_eq!(left, [bob.as_str()], "the erased account's highlights go");
    assert_eq!(
        test.count_rows("reader_items").await.expect("counted"),
        4,
        "what was kept stays"
    );

    let ws = common::workspace_of(&test, &[&bob]).await;
    seed_tenancy(&test, &ws, &bob).await;
    let trashed = format!("UPDATE workspaces SET deleted_at = now() WHERE id = '{ws}'");
    test.system()
        .execute_unchecked(&trashed)
        .await
        .expect("trashed");
    let refused = test
        .save_reader_clip((&ws, &bob), &page("https://t.example/", "t"), T0)
        .await;
    assert!(
        refused.expect_err("trashed").is_not_found(),
        "a trashed workspace keeps nothing new"
    );
    let purged = format!("DELETE FROM workspaces WHERE id = '{ws}'");
    test.system()
        .execute_unchecked(&purged)
        .await
        .expect("purged");
    for (table, left) in [
        ("reader_feeds", 2),
        ("reader_items", 4),
        ("reader_highlights", 1),
    ] {
        assert_eq!(
            test.system().count_rows(table).await.expect("counted"),
            left,
            "{table}: the purged workspace's go, the other's stay"
        );
    }
    test.teardown().await;
}
