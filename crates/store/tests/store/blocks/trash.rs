//! A deletion takes everything below a block along and a restore brings the whole deletion
//! back, while what follows the blocks waits.

use fvoci_model::Subscription;

use super::*;

/// Asserts that the board has every block of the tree once, and those of the second card
/// as they were.
async fn assert_whole(test: &Started, tree: &[Block]) {
    let blocks = test.blocks().await;
    assert_eq!(sorted_names(&blocks), sorted_names(tree), "each block once");
    for name in THE_OTHERS {
        let stored = block_named(tree, name);
        assert_eq!(&existing_block(test, &stored.id).await, stored, "{name}");
    }
}

/// Deleting a block takes everything below it along, at any depth, as one deletion: each
/// of them is in the trash as it was, with the one deletion time and the deleting user.
/// Undeleting any of them brings back the whole deletion, each on the block it was on, and
/// returns the block that was asked for.
#[tokio::test]
async fn a_block_goes_and_comes_back_with_everything_below_it() {
    let test = start().await;
    let [one, two] = users(&test, ["deleter", "restorer"]).await;
    let mut tree = test.insert_named(&CARD_TREE).await;
    for asked in ["card", "deepest"] {
        let deleted = test.delete_block(id_of(&tree, "card"), &one).await;
        deleted.expect("the card is deleted");
        assert_eq!(names(&test.blocks().await), THE_OTHERS, "all that is left");
        for name in THE_OTHERS {
            let stored = block_named(&tree, name);
            assert_eq!(&existing_block(&test, &stored.id).await, stored, "{name}");
            assert_not_in_trash(&test, &stored.id).await;
        }
        let card = block_in_trash(&test, id_of(&tree, "card")).await;
        let deleted_at = card.block.deleted_at.expect("deletion time");
        assert_is_now(deleted_at, "the deletion time of the card");
        for name in CARD_AND_BELOW {
            let stored = block_named(&tree, name);
            assert_no_block(&test, &stored.id).await;
            let deleted = block_in_trash(&test, &stored.id).await;
            assert_eq!(deleted.deleted_by, one, "who deleted {name}");
            let expected = Block {
                deleted_at: Some(deleted_at),
                ..stored.clone()
            };
            assert_eq!(deleted.block, expected, "{name} is there as it was");
        }

        let asked = id_of(&tree, asked).to_owned();
        let restored = test.undelete_block(&asked, &two).await;
        let restored = restored.expect("the deletion is restored");
        assert_eq!(restored.id, asked, "the block asked for is returned");
        assert_eq!(restored, existing_block(&test, &asked).await, "as stored");
        assert_is_now(restored.updated_at, "the time of the restore");
        assert_restored(&test, &tree, &CARD_AND_BELOW, restored.updated_at).await;
        assert_whole(&test, &tree).await;
        tree = test.blocks().await;
    }
}

/// A block that was deleted on its own has nothing to come back to while the card it was
/// on is in the trash: undeleting it finds nothing and changes nothing. Restoring the
/// card does not bring it back, since it went with another deletion; after that it can
/// be restored.
#[tokio::test]
async fn a_child_deleted_before_its_card_comes_back_only_after_the_card() {
    let test = start().await;
    let tree = test.insert_named(&CARD_TREE).await;
    let [card_id, deepest_id] = ["card", "deepest"].map(|name| id_of(&tree, name));

    // The attachment goes on its own, then the card with the sub-cards and comment left on it.
    test.delete(deepest_id).await;
    test.delete(card_id).await;
    let left = test.blocks().await;
    assert_eq!(names(&left), THE_OTHERS, "all that was on the card is gone");
    let trash = trash_of(&test, &tree, &CARD_AND_BELOW).await;

    assert_undelete_finds_nothing(&test, deepest_id, &test.user).await;
    assert_eq!(test.blocks().await, left, "nothing came back");
    let after = trash_of(&test, &tree, &CARD_AND_BELOW).await;
    assert_eq!(after, trash, "the trash is as it was");

    let card = test.undelete(card_id).await;
    let with_the_card = ["card", "text", "comment", "below"];
    assert_restored(&test, &tree, &with_the_card, card.updated_at).await;
    let deepest = trash_of(&test, &tree, &["deepest"]).await;
    assert_eq!(deepest, trash[4..], "deleted before the card, there still");
    assert_no_block(&test, deepest_id).await;

    let deepest = test.undelete(deepest_id).await;
    assert_eq!(deepest.parent_id, id_of(&tree, "below"), "on its card");
    assert_restored(&test, &tree, &["deepest"], deepest.updated_at).await;
    assert_whole(&test, &tree).await;
}

/// Undeleting finds nothing under the identifier of a block that exists, under one that
/// nothing has and under text that is no identifier, and writes nothing: a child in the
/// trash does not come back with a parent that is not.
#[tokio::test]
async fn undelete_block_of_what_is_not_in_the_trash_is_not_found_and_writes_nothing() {
    let test = start().await;
    let [restorer] = users(&test, ["restorer"]).await;
    let tree = test.insert_named(&CARD_TREE).await;
    test.delete(id_of(&tree, "deepest")).await;
    test.delete(id_of(&tree, "other card")).await;
    let deleted = ["deepest", "other card", "other text"];
    let before = (test.blocks().await, trash_of(&test, &tree, &deleted).await);

    let unknown = new_id();
    for not_deleted in [
        id_of(&tree, "card"),
        // Its child is in the trash.
        id_of(&tree, "below"),
        &unknown,
        "no-identifier",
        "",
    ] {
        assert_undelete_finds_nothing(&test, not_deleted, &restorer).await;
        let after = (test.blocks().await, trash_of(&test, &tree, &deleted).await);
        assert_eq!(after, before, "undeleting {not_deleted:?} changed nothing");
        assert_not_in_trash(&test, not_deleted).await;
    }
}

/// The subscriptions to a block pause in the trash, return on restore, and end on purge.
#[tokio::test]
async fn subscriptions_to_a_deleted_block_pause_in_trash_and_return_on_restore() {
    let test = start().await;
    let [watcher] = users(&test, ["watcher"]).await;
    let mut tree = named_blocks(&test.board, &CARD_TREE);
    common::insert_blocks(&test.telling_nobody(), &mut tree, &test.user).await;
    let [card, deepest, other] = ["card", "deepest", "other card"].map(|name| id_of(&tree, name));
    let follows = [
        ("card", &watcher),
        ("deepest", &watcher),
        ("other card", &watcher),
        ("card", &test.user),
    ];
    for (name, user_id) in follows {
        let followed = block_named(&tree, name);
        let subscription = Subscription {
            block_type: followed.block_type,
            block_id: followed.id.clone(),
            user_id: user_id.clone(),
            notified_at: 0,
            created_at: 0,
            deleted_at: None,
        };
        let subscribed = test.create_subscription(subscription).await;
        subscribed.expect("subscribed");
    }
    // The blocks the watcher follows, and those the user does.
    let followed = async || {
        let mut followed = [Vec::new(), Vec::new()];
        for (ids, user_id) in followed.iter_mut().zip([&watcher, &test.user]) {
            let subscriptions = test.get_subscriptions(user_id).await;
            for subscription in subscriptions.expect("read") {
                ids.push(subscription.block_id);
            }
            ids.sort();
        }
        followed
    };
    let mut all = strings([card, deepest, other]);
    all.sort();
    let paused = [strings([other]), Vec::new()];

    test.delete(card).await;
    for block_id in [card, deepest] {
        not_found(test.get_subscription(block_id, &watcher).await);
        let subscribers = test.get_subscribers_for_block(block_id).await;
        assert!(subscribers.expect("read").is_empty(), "nobody is told");
    }
    assert_eq!(followed().await, paused);

    test.undelete(card).await;
    existing_block(&test, deepest).await;
    for (name, user_id) in follows {
        let back = test.get_subscription(id_of(&tree, name), user_id).await;
        back.expect("the subscription is there");
    }
    assert_eq!(followed().await, [all, strings([card])]);

    test.delete(card).await;
    test.purge_trash(i64::MAX).await.expect("purge trash");
    not_found(test.get_deleted_block(card).await);
    assert_eq!(followed().await, paused);
}
