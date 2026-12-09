//! Store integration tests for `inline_comment_threads` and `inline_comment_messages`:
//! CRUD, status filtering, ordering, bounded limits (300 threads/block, 100 messages/thread),
//! `@mention` notification outbox with Diary/personal isolation, account erasure, and
//! workspace purge.

use fvoci_model::inline_comment::{
    INLINE_COMMENT_BODY_MAX_CHARS, INLINE_COMMENT_CHARS_PER_BLOCK_MAX,
    INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX, INLINE_COMMENT_MESSAGES_PER_THREAD_MAX,
    INLINE_COMMENT_THREADS_PER_BLOCK_MAX, InlineCommentMessagePatch, InlineCommentStatus,
    InlineCommentStatusFilter, NewInlineCommentMessage, NewInlineCommentThread,
};
use fvoci_model::{Block, BlockType, Container, ContainerKind, ContainerVisibility, new_id};
use fvoci_store::inline_comments::InlineCommentPlace;
use fvoci_store::{Erasing, ErasureEnd, ErasureStart, Store, StoreError};

use crate::common;

/// Seeds one inline comment thread and one message for cross-organization RLS checks.
pub(crate) async fn seed_tenancy(
    store: &Store,
    container: &Container,
    block_id: &str,
    user_id: &str,
) {
    let place = InlineCommentPlace {
        workspace_id: &container.workspace_id,
        container_id: &container.id,
        block_id,
    };
    let req = NewInlineCommentThread {
        anchor_quote: "anchored excerpt".to_owned(),
        body: "tenancy inline comment".to_owned(),
        mentions: Vec::new(),
        anchor: None,
    }
    .check_request()
    .expect("valid inline thread request");
    store
        .create_inline_comment_thread(place, user_id, &req, 10_000)
        .await
        .expect("inline comment thread seeded");
}

async fn seed_wiki_page(store: &Store, workspace_id: &str, user_id: &str) -> (Container, Block) {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: "Review Wiki".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut wiki, user_id)
        .await
        .expect("wiki created");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Spec".to_owned(),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut page), user_id).await;
    (wiki, page)
}

#[tokio::test]
async fn inline_comment_crud_and_status_filtering() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };

    let t1 = test
        .create_inline_comment_thread(
            place,
            &alice,
            &NewInlineCommentThread {
                anchor_quote: "first quote".to_owned(),
                body: "First note".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            1_000,
        )
        .await
        .expect("thread 1 created");
    assert_eq!(t1.status, InlineCommentStatus::Open);
    assert_eq!(t1.messages.len(), 1);

    let reply = test
        .add_inline_comment_message(
            place,
            &t1.id,
            &bob,
            &NewInlineCommentMessage {
                body: "Looks good".to_owned(),
                mentions: Vec::new(),
            }
            .check_request()
            .expect("valid"),
            2_000,
        )
        .await
        .expect("reply added");

    let edited = test
        .patch_inline_comment_message(
            place,
            (&t1.id, &reply.id),
            &bob,
            &NewInlineCommentMessage {
                body: "Looks great".to_owned(),
                mentions: Vec::new(),
            }
            .check_request()
            .expect("valid"),
            3_000,
        )
        .await
        .expect("reply edited");
    assert_eq!(edited.body, "Looks great");
    assert_eq!(edited.edited_at, Some(3_000));

    let resolved = test
        .set_inline_comment_thread_status(
            place,
            &t1.id,
            InlineCommentStatus::Resolved,
            &alice,
            4_000,
        )
        .await
        .expect("resolved");
    assert_eq!(resolved.status, InlineCommentStatus::Resolved);
    assert_eq!(resolved.resolved_by.as_deref(), Some(alice.as_str()));
    assert_eq!(resolved.resolved_at, Some(4_000));

    assert_eq!(
        test.list_inline_comment_threads(ws, &page.id, InlineCommentStatusFilter::Open)
            .await
            .expect("listed open"),
        Vec::new()
    );
    assert_eq!(
        test.list_inline_comment_threads(ws, &page.id, InlineCommentStatusFilter::Resolved)
            .await
            .expect("listed resolved")
            .len(),
        1
    );

    let reopened = test
        .set_inline_comment_thread_status(place, &t1.id, InlineCommentStatus::Open, &bob, 5_000)
        .await
        .expect("reopened");
    assert_eq!(reopened.status, InlineCommentStatus::Open);
    assert_eq!(reopened.resolved_by, None);
    assert_eq!(reopened.resolved_at, None);

    test.teardown().await;
}

#[tokio::test]
async fn inline_comment_deleting_last_message_removes_empty_thread() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };
    let t1 = test
        .create_inline_comment_thread(
            place,
            &alice,
            &NewInlineCommentThread {
                anchor_quote: "quote".to_owned(),
                body: "First".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            1_000,
        )
        .await
        .expect("thread created");
    let reply = test
        .add_inline_comment_message(
            place,
            &t1.id,
            &bob,
            &NewInlineCommentMessage {
                body: "Second".to_owned(),
                mentions: Vec::new(),
            }
            .check_request()
            .expect("valid"),
            2_000,
        )
        .await
        .expect("reply added");

    assert!(
        test.delete_inline_comment_message(place, (&t1.id, &reply.id), 3_000)
            .await
            .expect("deleted reply")
    );
    let after_one = test
        .get_inline_comment_thread(ws, &page.id, &t1.id)
        .await
        .expect("fetched")
        .expect("thread still exists");
    assert_eq!(after_one.messages.len(), 1);

    assert!(
        test.delete_inline_comment_message(place, (&t1.id, &t1.messages[0].id), 4_000)
            .await
            .expect("deleted last message")
    );
    assert!(
        test.get_inline_comment_thread(ws, &page.id, &t1.id)
            .await
            .expect("fetched")
            .is_none(),
        "deleting the last message removes the empty thread"
    );

    test.teardown().await;
}

#[tokio::test]
async fn inline_comment_enforces_thread_and_message_limits() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };

    let first = test
        .create_inline_comment_thread(
            place,
            &alice,
            &NewInlineCommentThread {
                anchor_quote: "seed".to_owned(),
                body: "first".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            1_000,
        )
        .await
        .expect("seed thread");

    let org = test.tenant().org_id().expect("org id");
    test.execute_unchecked(&format!(
        "INSERT INTO inline_comment_threads \
         (id, org_id, workspace_id, container_id, block_id, anchor_quote, status, \
          created_by, created_at, updated_at) \
         SELECT gen_random_uuid(), '{org}', '{ws}', '{}', '{}', 'q', 'open', '{alice}', \
                now(), now() \
         FROM generate_series(1, {})",
        wiki.id,
        page.id,
        INLINE_COMMENT_THREADS_PER_BLOCK_MAX - 1
    ))
    .await
    .expect("bulk seeded 299 more threads");

    let refused_thread = test
        .create_inline_comment_thread(
            place,
            &alice,
            &NewInlineCommentThread {
                anchor_quote: "overflow".to_owned(),
                body: "301st".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            2_000,
        )
        .await
        .expect_err("301st thread must be refused");
    assert!(matches!(refused_thread, StoreError::Refused(_)));

    test.execute_unchecked(&format!(
        "INSERT INTO inline_comment_messages \
         (id, org_id, thread_id, author_id, body, created_at) \
         SELECT gen_random_uuid(), '{org}', '{}', '{alice}', 'm', now() \
         FROM generate_series(1, {})",
        first.id,
        INLINE_COMMENT_MESSAGES_PER_THREAD_MAX - 1
    ))
    .await
    .expect("bulk seeded 99 more messages");

    let refused_msg = test
        .add_inline_comment_message(
            place,
            &first.id,
            &alice,
            &NewInlineCommentMessage {
                body: "101st".to_owned(),
                mentions: Vec::new(),
            }
            .check_request()
            .expect("valid"),
            3_000,
        )
        .await
        .expect_err("101st message must be refused");
    assert!(matches!(refused_msg, StoreError::Refused(_)));

    test.teardown().await;
}

#[tokio::test]
async fn inline_comment_mentions_notify_shared_only_and_exclude_personal_and_diary() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let carol = common::user(&test, "carol").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };

    test.create_inline_comment_thread(
        place,
        &alice,
        &NewInlineCommentThread {
            anchor_quote: "quote".to_owned(),
            body: "Ping @bob and @alice".to_owned(),
            mentions: vec![carol.clone()],
            anchor: None,
        }
        .check_request()
        .expect("valid"),
        5_000,
    )
    .await
    .expect("thread created");

    let due = test
        .due_notification_events(10_000, 20)
        .await
        .expect("due events");
    let recipients: Vec<&str> = due.iter().map(|e| e.recipient_id.as_str()).collect();
    assert!(
        recipients.contains(&bob.as_str()),
        "bob mentioned by @handle"
    );
    assert!(
        recipients.contains(&carol.as_str()),
        "carol mentioned by id"
    );
    assert!(
        !recipients.contains(&alice.as_str()),
        "author not self-notified"
    );

    // Diary container inside personal space must never enqueue notification_outbox rows.
    let (own, own_ws) = common::in_own_space(&test, &alice).await;
    let mut diary = Container {
        id: new_id(),
        workspace_id: own_ws.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Diary,
        title: "Personal Diary".to_owned(),
        ..Container::default()
    };
    own.insert_container_with_admin(&mut diary, &alice)
        .await
        .expect("diary created");
    let mut fields = fvoci_model::JsonMap::new();
    fields.insert(
        "date".to_owned(),
        serde_json::Value::String("2026-11-22".to_owned()),
    );
    let mut entry = Block {
        id: new_id(),
        container_id: diary.id.clone(),
        block_type: BlockType::Entry,
        title: "2026-11-22".to_owned(),
        fields,
        ..Block::default()
    };
    common::insert_blocks(&own, std::slice::from_mut(&mut entry), &alice).await;
    own.create_inline_comment_thread(
        InlineCommentPlace {
            workspace_id: &own_ws,
            container_id: &diary.id,
            block_id: &entry.id,
        },
        &alice,
        &NewInlineCommentThread {
            anchor_quote: "secret".to_owned(),
            body: "note @bob".to_owned(),
            mentions: vec![bob.clone()],
            anchor: None,
        }
        .check_request()
        .expect("valid"),
        6_000,
    )
    .await
    .expect("direct store call");
    assert_eq!(
        own.count_rows("notification_outbox")
            .await
            .expect("counted"),
        0,
        "diary/personal space must produce zero notification outbox rows"
    );

    test.teardown().await;
}

#[tokio::test]
async fn inline_comments_handle_account_erasure() {
    let test = common::setup().await;
    let founder = common::user(&test, "founder").await;
    let leaver = common::user(&test, "leaver").await;
    let ws = &test.workspace_id;

    let (wiki, page) = seed_wiki_page(&test, ws, &founder).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };
    let thread = test
        .create_inline_comment_thread(
            place,
            &leaver,
            &NewInlineCommentThread {
                anchor_quote: "shared text".to_owned(),
                body: "comment from leaver".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            2_000,
        )
        .await
        .expect("thread created");
    test.set_inline_comment_thread_status(
        place,
        &thread.id,
        InlineCommentStatus::Resolved,
        &leaver,
        3_000,
    )
    .await
    .expect("resolved by leaver");

    // Erase leaver account.
    let started = test
        .system()
        .begin_account_erasure(&leaver, 4_000, Erasing::AtOnce)
        .await
        .expect("begin erasure");
    assert!(
        matches!(started, ErasureStart::Begun(_)),
        "expected begun: {started:?}"
    );
    for org_id in test
        .system()
        .organizations_of_account(&leaver)
        .await
        .expect("listed")
    {
        test.for_org(&org_id)
            .expect("org")
            .erase_account_from_organization(&leaver, Erasing::AtOnce)
            .await
            .expect("org erased");
    }
    assert_eq!(
        test.system()
            .finish_account_erasure(&leaver, 5_000)
            .await
            .expect("finish erasure"),
        ErasureEnd::Erased
    );

    let after = test
        .get_inline_comment_thread(ws, &page.id, &thread.id)
        .await
        .expect("read thread")
        .expect("shared thread preserved");
    assert_eq!(after.created_by, None);
    assert_eq!(after.resolved_by, None);
    assert_eq!(after.resolved_at, Some(3_000));
    assert_eq!(after.messages[0].author_id, None);
    assert_eq!(after.messages[0].body, "comment from leaver");

    test.teardown().await;
}

#[tokio::test]
async fn inline_comments_removed_by_workspace_purge() {
    let test = common::setup().await;
    let owner = common::user(&test, "purge-owner").await;
    let extra_ws = fvoci_model::Workspace {
        id: new_id(),
        title: "Ephemeral".to_owned(),
        ..fvoci_model::Workspace::default()
    };
    test.create_named_workspace(&extra_ws, &owner)
        .await
        .expect("extra workspace");
    test.add_workspace_member(&extra_ws.id, &owner, fvoci_model::WorkspaceRole::Admin)
        .await
        .expect("owner joins extra workspace");
    let (w2, p2) = seed_wiki_page(&test, &extra_ws.id, &owner).await;
    seed_tenancy(&test, &w2, &p2.id, &owner).await;
    assert_eq!(
        test.count_rows("inline_comment_threads")
            .await
            .expect("threads"),
        1
    );
    assert_eq!(
        test.trash_workspace(&extra_ws.id, &owner)
            .await
            .expect("trashed"),
        fvoci_store::WorkspaceTrashing::Done
    );
    test.purge_workspace(&extra_ws.id, i64::MAX)
        .await
        .expect("workspace purged");
    assert_eq!(
        test.count_rows("inline_comment_threads")
            .await
            .expect("threads"),
        0
    );
    assert_eq!(
        test.count_rows("inline_comment_messages")
            .await
            .expect("messages"),
        0
    );

    test.teardown().await;
}

/// A thread goes to the trash with its page, or with the wiki the page is on, and comes
/// back with it, messages and all; it goes for good when the page does.
#[tokio::test]
async fn inline_comment_threads_come_back_from_the_trash_and_go_with_their_block() {
    let test = common::setup().await;
    let alice = common::user(&test, "trash-alice").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    seed_tenancy(&test, &wiki, &page.id, &alice).await;
    let all = InlineCommentStatusFilter::All;

    test.delete_block(&page.id, &alice)
        .await
        .expect("page trashed");
    test.undelete_block(&page.id, &alice)
        .await
        .expect("page restored");
    let back = test
        .list_inline_comment_threads(ws, &page.id, all)
        .await
        .expect("listed after the page came back");
    assert_eq!(back.len(), 1, "the thread comes back with its page");
    assert_eq!(back[0].messages.len(), 1, "and its message with it");

    test.delete_container(&wiki.id, &alice)
        .await
        .expect("wiki trashed");
    test.undelete_container(&wiki.id, &alice)
        .await
        .expect("wiki restored");
    let back = test
        .list_inline_comment_threads(ws, &page.id, all)
        .await
        .expect("listed after the wiki came back");
    assert_eq!(back.len(), 1, "the thread comes back with its wiki");

    test.delete_block(&page.id, &alice)
        .await
        .expect("page trashed again");
    test.purge_trash(i64::MAX).await.expect("trash emptied");
    for table in ["inline_comment_threads", "inline_comment_messages"] {
        assert_eq!(test.count_rows(table).await.expect("counted"), 0, "{table}");
    }

    test.teardown().await;
}

/// The threads of one block hold so many messages, and so much text, together: what
/// lists them answers with stays bounded however many threads and replies there are.
#[tokio::test]
async fn inline_comment_threads_of_a_block_hold_a_bounded_budget() {
    let test = common::setup().await;
    let alice = common::user(&test, "budget-alice").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };
    let reply = |length: usize| {
        NewInlineCommentMessage {
            body: "b".repeat(length),
            mentions: Vec::new(),
        }
        .check_request()
        .expect("valid")
    };
    let edit = |body: &str| {
        InlineCommentMessagePatch {
            body: body.to_owned(),
            mentions: Vec::new(),
        }
        .check_request()
        .expect("valid")
    };
    let new_thread = NewInlineCommentThread {
        anchor_quote: "q".to_owned(),
        body: "x".to_owned(),
        mentions: Vec::new(),
        anchor: None,
    }
    .check_request()
    .expect("valid");
    let first = test
        .create_inline_comment_thread(place, &alice, &new_thread, 1_000)
        .await
        .expect("first thread");

    // Another thread holds long messages, past its own hundred: what counts is the block's.
    let org = test.tenant().org_id().expect("org id");
    let long = INLINE_COMMENT_BODY_MAX_CHARS;
    let held_long = INLINE_COMMENT_CHARS_PER_BLOCK_MAX / long - 2;
    let other = new_id();
    test.execute_unchecked(&format!(
        "INSERT INTO inline_comment_threads (id, org_id, workspace_id, container_id, \
         block_id, anchor_quote, status, created_by, created_at, updated_at) \
         VALUES ('{other}', '{org}', '{ws}', '{}', '{}', 'q', 'open', '{alice}', now(), now())",
        wiki.id, page.id
    ))
    .await
    .expect("another thread seeded");
    test.execute_unchecked(&format!(
        "INSERT INTO inline_comment_messages (id, org_id, thread_id, author_id, body, created_at) \
         SELECT gen_random_uuid(), '{org}', '{other}', '{alice}', repeat('a', {long}), now() \
         FROM generate_series(1, {held_long})"
    ))
    .await
    .expect("long messages seeded");
    let room = INLINE_COMMENT_CHARS_PER_BLOCK_MAX - 1 - held_long * long;
    assert!(room > long && room - long < long, "{room}");
    let (thread, now) = (first.id.as_str(), 2_000);
    test.add_inline_comment_message(place, thread, &alice, &reply(long), now)
        .await
        .expect("a reply within the budget");
    let past = test
        .add_inline_comment_message(place, thread, &alice, &reply(room - long + 1), now)
        .await;
    assert!(matches!(past, Err(StoreError::Refused(_))), "{past:?}");
    test.add_inline_comment_message(place, thread, &alice, &reply(room - long), now)
        .await
        .expect("a reply that brings the text to the budget");
    let message = (thread, first.messages[0].id.as_str());
    let longer = test
        .patch_inline_comment_message(place, message, &alice, &edit("xy"), 3_000)
        .await;
    assert!(matches!(longer, Err(StoreError::Refused(_))), "{longer:?}");
    test.patch_inline_comment_message(place, message, &alice, &edit("y"), 3_000)
        .await
        .expect("an edit that keeps the length fits in place of what it replaces");

    // Short messages up to the count, three of them the first thread's: no thread more.
    test.execute_unchecked(&format!(
        "DELETE FROM inline_comment_messages WHERE thread_id = '{other}'"
    ))
    .await
    .expect("the long messages removed");
    test.execute_unchecked(&format!(
        "INSERT INTO inline_comment_messages (id, org_id, thread_id, author_id, body, created_at) \
         SELECT gen_random_uuid(), '{org}', '{other}', '{alice}', 'c', now() \
         FROM generate_series(1, {})",
        INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX - 3
    ))
    .await
    .expect("short messages seeded up to the count");
    let refused = test
        .create_inline_comment_thread(place, &alice, &new_thread, 4_000)
        .await;
    assert!(
        matches!(refused, Err(StoreError::Refused(_))),
        "{refused:?}"
    );

    test.teardown().await;
}

/// An edit of a message tells only the users it names that the text before did not:
/// fixing a typo tells nobody again.
#[tokio::test]
async fn an_edited_inline_comment_tells_only_who_it_names_anew() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let carol = common::user(&test, "carol").await;
    let ws = &test.workspace_id;
    let (wiki, page) = seed_wiki_page(&test, ws, &alice).await;
    let place = InlineCommentPlace {
        workspace_id: ws,
        container_id: &wiki.id,
        block_id: &page.id,
    };
    let made = test
        .create_inline_comment_thread(
            place,
            &alice,
            &NewInlineCommentThread {
                anchor_quote: "quote".to_owned(),
                body: "Ping @bob".to_owned(),
                mentions: Vec::new(),
                anchor: None,
            }
            .check_request()
            .expect("valid"),
            5_000,
        )
        .await
        .expect("thread created");
    let noted = async || {
        test.texts_unchecked(
            "SELECT recipient_id::text || ':' || seq::text FROM notification_outbox ORDER BY 1",
        )
        .await
        .expect("outbox read")
    };
    let before = noted().await;
    assert_eq!(before, [format!("{bob}:5000")]);

    test.patch_inline_comment_message(
        place,
        (&made.id, &made.messages[0].id),
        &alice,
        &InlineCommentMessagePatch {
            body: "Ping @bob and @carol".to_owned(),
            mentions: Vec::new(),
        }
        .check_request()
        .expect("valid"),
        6_000,
    )
    .await
    .expect("edited");
    let mut want = vec![format!("{bob}:5000"), format!("{carol}:6000")];
    want.sort();
    assert_eq!(
        noted().await,
        want,
        "bob was told before; carol is named anew"
    );

    test.teardown().await;
}
