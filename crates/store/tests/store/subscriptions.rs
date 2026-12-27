//! Integration tests for block subscriptions, subscriber queries, and cascade cleanup.

use std::time::Duration;

use fvoci_model::{Block, BlockType, ContainerRole, Subscription, new_id};
use fvoci_store::testing::time_sql;
use fvoci_store::{BlockFilter, MemberChange, Store, StoreError};

use crate::calls::{exact_not_found, run};
use crate::common::{self, TestStore};
use crate::rows::{member, new_block, save_members, users};

const NOBODY: [&str; 0] = [];

/// A store whose users subscribe to its blocks.
struct Followed(TestStore);

impl std::ops::Deref for Followed {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.0
    }
}

/// `num` cards, each on its own board in a fresh workspace, written quietly
/// ([`Store::telling_nobody`]) so tests control subscriptions explicitly.
async fn cards(store: &Store, author: &str, num: usize) -> Vec<Block> {
    let workspace = common::workspace(store).await;
    let boards = common::create_test_boards(store, &workspace, author, num).await;
    let on_each = boards.iter();
    let on_each = on_each.map(|board| new_block(&board.id, "", BlockType::Card));
    let mut blocks: Vec<Block> = on_each.collect();
    common::insert_blocks(&store.telling_nobody(), &mut blocks, author).await;
    blocks
}

/// Another block of the board of `beside`, below `parent` when it names one, which its
/// author follows for having written it.
async fn another(store: &Store, author: &str, beside: &Block, parent: &str) -> Block {
    let kind = match parent {
        "" => BlockType::Card,
        _ => BlockType::Attachment,
    };
    let mut block = [new_block(&beside.container_id, parent, kind)];
    common::insert_blocks(store, &mut block, author).await;
    let [block] = block;
    block
}

/// A subscription of the user to `block`, as a caller asks for it.
fn subscription(block: &Block, user_id: &str) -> Subscription {
    Subscription {
        block_type: block.block_type,
        block_id: block.id.clone(),
        user_id: user_id.to_owned(),
        notified_at: 0,
        created_at: 0,
        deleted_at: None,
    }
}

fn sorted(blocks: &[&Block]) -> Vec<String> {
    let mut ids: Vec<String> = blocks.iter().map(|block| block.id.clone()).collect();
    ids.sort();
    ids
}

/// Lets the clock of the store move on.
async fn a_moment() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}

impl Followed {
    async fn start() -> Self {
        Self(common::setup().await)
    }

    async fn subscribe(&self, asked: Subscription) -> Subscription {
        let made = self.create_subscription(asked).await;
        made.expect("the user subscribes")
    }

    /// Each of the users subscribes to each of the blocks.
    async fn follow(&self, users: &[&String], blocks: &[&Block]) {
        for user_id in users {
            for block in blocks {
                let made = self.subscribe(subscription(block, user_id)).await;
                let is_stamped = made.created_at > 0 && made.notified_at > 0;
                let is_live = is_stamped && made.deleted_at.is_none();
                assert!(is_live, "stamped, and not deleted");
            }
        }
    }

    async fn unfollow(&self, user_id: &str, block: &Block) {
        let ended = self.delete_subscription(&block.id, user_id).await;
        ended.expect("the user unsubscribes");
    }

    async fn stored(&self, block: &Block, user_id: &str) -> Subscription {
        let stored = self.get_subscription(&block.id, user_id).await;
        stored.expect("the subscription is found")
    }

    /// The subscriptions of the user, as they are listed.
    async fn listed(&self, user_id: &str) -> Vec<Subscription> {
        let listed = self.get_subscriptions(user_id).await;
        listed.expect("the subscriptions of a user are listed")
    }

    /// The identifiers of the blocks the user is subscribed to, as they are listed.
    async fn listed_blocks(&self, user_id: &str) -> Vec<String> {
        let listed = self.listed(user_id).await.into_iter();
        listed.map(|subscription| subscription.block_id).collect()
    }

    /// Asserts that the user is subscribed to these blocks and to no other.
    #[track_caller]
    fn follows(&self, user_id: &str, blocks: &[&Block], what: &str) -> impl Future<Output = ()> {
        let at = std::panic::Location::caller();
        async move {
            let mut followed = self.listed_blocks(user_id).await;
            followed.sort();
            assert_eq!(followed, sorted(blocks), "{at}: {what}");
        }
    }

    /// The subscribers of a block, as they are listed; they are counted as many.
    async fn followers(&self, block_id: &str) -> Vec<String> {
        let subscribers = self.get_subscribers_for_block(block_id).await;
        let subscribers = subscribers.expect("the subscribers are listed");
        let counted = self.get_subscribers_count_for_block(block_id).await;
        let counted = counted.expect("the subscribers are counted");
        assert_eq!(usize::try_from(counted), Ok(subscribers.len()), "counted");
        let subscribers = subscribers.into_iter().map(|subscriber| {
            assert_ne!(subscriber.notified_at, 0, "notified when it was made");
            subscriber.user_id
        });
        subscribers.collect()
    }
}

/// A user lists every subscription of theirs and a block every subscriber, however many
/// there are, and nobody else's. Neither non-UUID text nor an unknown identifier has any.
#[tokio::test]
async fn subscriptions_are_listed_by_their_subscriber_and_by_their_block() {
    let test = Followed::start().await;
    let author = common::user(&test, "author").await;
    let blocks = cards(&test, &author, 51).await;
    let (unread, read) = blocks.split_last().expect("many blocks");
    let mut readers = Vec::new();
    for index in 0..50 {
        readers.push(common::user(&test, &format!("reader{index}")).await);
        test.follow(&[&readers[index]], &[&read[0]]).await;
    }
    let all: Vec<&Block> = read.iter().collect();
    test.follow(&[&readers[0]], &all[1..]).await;

    test.follows(&readers[0], &all, "each of 50").await;
    test.follows(&readers[1], &all[..1], "one").await;
    test.follows(&author, &[], "none").await;
    assert_eq!(test.followers(&read[1].id).await, readers[..1]);
    let mut followers = test.followers(&read[0].id).await;
    followers.sort();
    readers.sort();
    assert_eq!(followers, readers, "each of 50");
    assert_eq!(test.followers(&unread.id).await, NOBODY);

    let nothing = new_id();
    for id in ["bogus", &nothing] {
        assert_eq!(test.listed(id).await, []);
        assert_eq!(test.followers(id).await, NOBODY);
        exact_not_found(test.get_subscription(id, id).await);
    }
    exact_not_found(test.delete_subscription(&nothing, &nothing).await);
    let refused = test.delete_subscription("bogus", "bogus").await;
    assert!(
        matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == "bogus"),
        "got {refused:?}"
    );
}

// Subscription lifecycle invariants: a subscription is a live row while active and ends
// when its block, its subscriber, or the subscriber's board membership ends.

/// Subscribing to what one is subscribed to keeps the subscription: its creation time
/// and its types stay, whatever the second request gives, and the notification time is
/// renewed. What comes back is the subscription as it is stored.
#[tokio::test]
async fn resubscribing_keeps_the_stored_creation_time() {
    let test = Followed::start().await;
    let user = common::user(&test, "reader").await;
    let block = &cards(&test, &user, 1).await[0];

    let first = test.subscribe(subscription(block, &user)).await;
    assert_ne!(first.created_at, 0, "stamped with the current time");
    let made = Subscription {
        notified_at: first.created_at,
        created_at: first.created_at,
        ..subscription(block, &user)
    };
    assert_eq!(first, made, "notified when it was made, and not ended");
    assert_eq!(first.validate(), Ok(()), "valid as it is returned");
    assert_eq!(test.stored(block, &user).await, first, "as stored");

    a_moment().await;
    let asked = Subscription {
        block_type: BlockType::Attachment,
        ..subscription(block, &user)
    };
    let second = test.subscribe(asked).await;
    let (then, now) = (first.notified_at, second.notified_at);
    assert!(now > then, "renewed: {now} after {then}");
    let renewed = Subscription {
        notified_at: now,
        ..first
    };
    assert_eq!(second, renewed, "the creation time and the types stay");
    assert_eq!(test.stored(block, &user).await, second, "as stored");
    test.follows(&user, &[block], "one subscription, not two")
        .await;
    assert_eq!(test.followers(&block.id).await, [user], "one, not two");
}

/// The subscriptions of a subscriber are listed oldest first, and those made at the
/// same time by the identifier of their block. Subscribing again does not move a
/// subscription: it keeps its creation time.
#[tokio::test]
async fn subscriptions_of_a_subscriber_are_listed_oldest_first() {
    let test = Followed::start().await;
    let user = common::user(&test, "reader").await;
    let blocks = cards(&test, &user, 4).await;
    // Subscribed to in an order that is not the order of the identifiers.
    let in_order = [&blocks[2], &blocks[0], &blocks[3], &blocks[1]];
    for block in in_order {
        test.follow(&[&user], &[block]).await;
        a_moment().await;
    }
    let expected = in_order.map(|block| block.id.clone());
    assert_eq!(test.listed_blocks(&user).await, expected, "oldest first");
    test.follow(&[&user], &in_order[..1]).await;
    let listed = test.listed_blocks(&user).await;
    assert_eq!(listed, expected, "the renewed one is still the oldest");

    // Made at the same time, as far as the store knows: listed by block.
    let at_once = format!("UPDATE subscriptions SET created_at = {}", time_sql(1));
    run(&test, at_once).await;
    let listed = test.listed_blocks(&user).await;
    assert_eq!(listed, common::sorted_ids(&blocks), "by their block");
}

/// Unsubscribing deletes the subscription: it is not found, not listed with its
/// subscriber or its block and not counted, and unsubscribing a second time returns
/// not-found.
#[tokio::test]
async fn unsubscribing_deletes_the_subscription() {
    let test = Followed::start().await;
    let [leaver, stayer] = users(&test, ["leaver", "stayer"]).await;
    let block = &cards(&test, &leaver, 1).await[0];
    test.follow(&[&leaver, &stayer], &[block]).await;
    test.unfollow(&leaver, block).await;

    let missing = test.get_subscription(&block.id, &leaver).await;
    let missing = missing.expect_err("the subscription is gone");
    let again = test.delete_subscription(&block.id, &leaver).await;
    let again = again.expect_err("there is nothing to unsubscribe from");
    let named = format!(
        "{{subscription BlockID={} UserID={leaver}}} not found",
        block.id
    );
    for error in [missing, again] {
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
        assert_eq!(error.to_string(), named, "it names the subscription");
    }
    test.follows(&leaver, &[], "no subscription is left").await;
    assert_eq!(test.followers(&block.id).await, [stayer], "who stays");
}

/// Subscribing again after unsubscribing starts a new subscription: nothing of the old
/// one is left to keep, so the creation time and the block type are the new ones.
#[tokio::test]
async fn subscribing_again_after_unsubscribing_starts_a_new_subscription() {
    let test = Followed::start().await;
    let user = common::user(&test, "reader").await;
    let block = &cards(&test, &user, 1).await[0];
    let first = test.subscribe(subscription(block, &user)).await;
    a_moment().await;
    test.unfollow(&user, block).await;

    let asked = Subscription {
        block_type: BlockType::Attachment,
        ..subscription(block, &user)
    };
    let second = test.subscribe(asked.clone()).await;
    assert_eq!(test.stored(block, &user).await, second, "as stored");
    let (then, now) = (first.created_at, second.created_at);
    assert!(now > then, "the time is the new one: {now} after {then}");
    let new = Subscription {
        notified_at: now,
        created_at: now,
        ..asked
    };
    assert_eq!(second, new, "of the new type, notified when it was made");
    test.follows(&user, &[block], "one subscription").await;
}

/// A subscription requires an existing block and an existing user. If either is missing,
/// creating it returns not-found and stores nothing; one that names none, or gives text
/// that is no identifier, is refused as what it is.
#[tokio::test]
async fn a_subscription_to_no_block_or_by_no_user_is_refused() {
    let test = Followed::start().await;
    let user = common::user(&test, "reader").await;
    let block = &cards(&test, &user, 1).await[0];
    let (no_block, nobody) = (new_id(), new_id());
    let ask = async |block_type, block_id: &str, user_id: &str| {
        let asked = Subscription {
            block_type,
            block_id: block_id.to_owned(),
            ..subscription(block, user_id)
        };
        test.create_subscription(asked).await
    };
    for (block_id, user_id, what) in [
        (&no_block, &user, "no such block"),
        (&block.id, &nobody, "no such user"),
        (&no_block, &nobody, "neither"),
    ] {
        let refused = ask(BlockType::Card, block_id, user_id).await;
        assert!(
            matches!(refused, Err(StoreError::NotFound(_))),
            "{what}: got {refused:?}"
        );
        exact_not_found(test.get_subscription(block_id, user_id).await);
    }
    for (block_type, block_id) in [
        (BlockType::default(), ""),
        (BlockType::Card, ""),
        (BlockType::Card, &*block.id),
    ] {
        let refused = ask(block_type, block_id, "").await;
        assert!(
            matches!(refused, Err(StoreError::InvalidSubscription(_))),
            "{block_type:?} {block_id:?}: got {refused:?}"
        );
    }
    for (block_id, user_id, bogus) in [
        ("bogus-block", &*user, "bogus-block"),
        (&block.id, "bogus-user", "bogus-user"),
    ] {
        let refused = ask(BlockType::Card, block_id, user_id).await;
        assert!(
            matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == bogus),
            "{bogus}: got {refused:?}"
        );
    }
    test.follows(&user, &[], "nothing is stored").await;
    assert_eq!(test.followers(&block.id).await, NOBODY);
}

/// The subscriptions to a block go into the trash with the block, alone or below what
/// is deleted, and come back with it as they were: but that of a subscriber whose
/// account was erased meanwhile. Subscriptions to other blocks stay where they are.
#[tokio::test]
async fn deleting_a_block_takes_the_subscriptions_to_it_into_the_trash_and_back() {
    let test = Followed::start().await;
    let [author, reader, erased] = users(&test, ["author", "reader", "erased"]).await;
    let card = &cards(&test, &author, 1).await[0];
    let below = &another(&test, &author, card, &card.id).await;
    let other_card = &another(&test, &author, card, "").await;
    let all = [card, below, other_card];
    test.follow(&[&author, &reader, &erased], &all).await;
    let before = test.listed(&reader).await;

    // The card goes, and what is on it with it.
    let doomed = std::slice::from_ref(card);
    common::delete_blocks(&test, doomed, &author).await;
    for user in [&author, &reader] {
        test.follows(user, &[other_card], "the block that exists")
            .await;
    }
    for gone in [card, below] {
        assert_eq!(test.followers(&gone.id).await, NOBODY, "of a deleted one");
    }
    let at = time_sql(1);
    let erase = format!(
        "UPDATE users SET deleted_at = {at}, erase_started_at = {at}, erased_at = {at} \
         WHERE id = '{erased}'"
    );
    run(&test.system(), erase).await;

    let restored = test.undelete_block(&card.id, &author).await;
    assert_eq!(restored.expect("the card is restored").id, card.id);
    let on_the_board = BlockFilter::container(&card.container_id);
    let on_the_board = test.get_blocks(&on_the_board).await.expect("listed");
    for back in all {
        let is_there = common::contains_block_with_id(&on_the_board, &back.id);
        assert!(is_there, "with its card: {on_the_board:?}");
    }
    for user in [&author, &reader] {
        test.follows(user, &all, "back with their blocks").await;
    }
    let after = test.listed(&reader).await;
    assert_eq!(after, before, "as they were made, and last notified");
    let mut expected = [author.clone(), reader.clone()];
    expected.sort();
    for back in [card, below] {
        let mut followers = test.followers(&back.id).await;
        followers.sort();
        assert_eq!(followers, expected, "but whose account was erased");
    }

    // Deleted again and gone for good, they go with it.
    common::delete_blocks(&test, doomed, &author).await;
    let purged = test.purge_trash(i64::MAX).await;
    purged.expect("the trash is emptied");
    test.follows(&reader, &[other_card], "what is left").await;
}

/// The subscriptions to the blocks of a board go into the trash with the board, and
/// come back when it is restored with its blocks. Subscriptions to the blocks of other
/// boards stay.
#[tokio::test]
async fn deleting_a_board_takes_the_subscriptions_to_its_blocks_into_the_trash_and_back() {
    let test = Followed::start().await;
    let [author, reader] = users(&test, ["author", "reader"]).await;
    let blocks = cards(&test, &author, 2).await;
    let (doomed, elsewhere) = (&blocks[0], &blocks[1]);
    let both = [&author, &reader];
    test.follow(&both, &[doomed, elsewhere]).await;

    let deleted = test.delete_container(&doomed.container_id, &author).await;
    deleted.expect("the board is deleted");
    for user in both {
        test.follows(user, &[elsewhere], "the other board's").await;
    }
    let restored = test.undelete_container(&doomed.container_id, &author);
    restored.await.expect("the board is restored");
    let back = BlockFilter::container(&doomed.container_id);
    let back = test.get_blocks(&back).await.expect("listed");
    assert_eq!(common::sorted_ids(&back), sorted(&[doomed]));
    for user in both {
        let what = "back with the blocks of the board";
        test.follows(user, &[doomed, elsewhere], what).await;
    }
}

/// Subscribers come back ordered by the time they were last notified, and a
/// subscription that was ended is not among them.
#[tokio::test]
async fn subscribers_are_ordered_by_notification_time() {
    let test = Followed::start().await;
    let [first, second, third] = users(&test, ["first", "second", "third"]).await;
    let block = &cards(&test, &first, 1).await[0];
    for user in [&third, &second, &first] {
        test.follow(&[user], &[block]).await;
        a_moment().await;
    }
    let followers = test.followers(&block.id).await;
    let expected = [&third, &second, &first].map(String::clone);
    assert_eq!(followers, expected, "earliest notified first");
    test.unfollow(&second, block).await;
    assert_eq!(test.followers(&block.id).await, [third, first]);
}

/// Removing a member ends that user's subscriptions to the board's blocks, and nobody
/// else's and nothing on another board.
#[tokio::test]
async fn delete_member_ends_the_subscriptions_of_that_user_to_the_blocks_of_that_board() {
    let test = Followed::start().await;
    let [leaver, other] = users(&test, ["leaver", "other"]).await;
    let blocks = cards(&test, &leaver, 2).await;
    let (on_board, elsewhere) = (&blocks[0], &blocks[1]);
    let ended_before = &another(&test, &leaver, on_board, "").await;
    let also_on_board = &another(&test, &leaver, on_board, "").await;
    let board = on_board.container_id.as_str();
    let members = [&leaver, &other].map(|user| member(board, user, ContainerRole::Editor));
    save_members(&test, &members).await;
    let all = [on_board, elsewhere, ended_before, also_on_board];
    test.follow(&[&leaver, &other], &all).await;
    test.unfollow(&leaver, ended_before).await;
    let theirs = [on_board, elsewhere, also_on_board];
    test.follows(&leaver, &theirs, "before leaving").await;

    let no_member = test.delete_member(&elsewhere.container_id, &leaver).await;
    no_member.expect("removing a user who is no member succeeds");
    test.follows(&leaver, &theirs, "no membership, nothing ended")
        .await;
    let removed = test.delete_member(board, &leaver).await;
    removed.expect("the member is removed");
    test.follows(&leaver, &[elsewhere], "on another board")
        .await;
    test.follows(&other, &all, "those of a user who stays")
        .await;

    // Subscribing again starts a new subscription, as after unsubscribing.
    test.follow(&[&leaver], &[on_board]).await;
    test.follows(&leaver, &[on_board, elsewhere], "again").await;
}

/// A member who is removed with the check for the last administrator loses their
/// subscriptions to the board's blocks as with `delete_member`; a removal that is
/// refused, or of a user who is no member, ends nothing.
#[tokio::test]
async fn remove_member_ends_subscriptions_only_when_it_removes() {
    let test = Followed::start().await;
    let [admin, editor, stranger] = users(&test, ["admin", "editor", "stranger"]).await;
    let blocks = cards(&test, &admin, 2).await;
    let (on_board, elsewhere) = (&blocks[0], &blocks[1]);
    let board = on_board.container_id.as_str();
    let members = [
        member(board, &admin, ContainerRole::Admin),
        member(board, &editor, ContainerRole::Editor),
    ];
    save_members(&test, &members).await;
    let both = [on_board, elsewhere];
    test.follow(&[&admin, &editor, &stranger], &both).await;

    for (user, expected, left) in [
        (&admin, MemberChange::LastAdmin, &both[..]),
        (&stranger, MemberChange::NotAMember, &both),
        (&editor, MemberChange::Done, &both[1..]),
        // The subscriptions of the member who stays are as they were.
        (&admin, MemberChange::LastAdmin, &both),
    ] {
        let removal = test.remove_member(board, user).await.expect("answered");
        assert_eq!(removal, expected);
        test.follows(user, left, "after the removal").await;
    }
}
