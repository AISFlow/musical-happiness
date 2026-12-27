//! Store integration tests for `inline_comment_threads` and `inline_comment_messages`:
//! CRUD, status filtering, ordering, bounded limits (300 threads/block, 100 messages/thread),
//! `@mention` notification outbox with Diary/personal isolation, account erasure, and
//! workspace purge.

use std::ops::Deref;

use fvoci_model::inline_comment::{
    CheckedInlineCommentMessage, INLINE_COMMENT_BODY_MAX_CHARS, INLINE_COMMENT_CHARS_PER_BLOCK_MAX,
    INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX, INLINE_COMMENT_MESSAGES_PER_THREAD_MAX,
    INLINE_COMMENT_THREADS_PER_BLOCK_MAX, InlineCommentMessage, InlineCommentMessagePatch,
    InlineCommentStatus, InlineCommentStatusFilter, InlineCommentThread, NewInlineCommentMessage,
    NewInlineCommentThread,
};
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, Workspace, WorkspaceRole,
    new_id,
};
use fvoci_store::inline_comments::InlineCommentPlace;
use fvoci_store::{Erasing, Store, StoreError, WorkspaceTrashing};
use serde_json::json;

use crate::account_erasure::erase;
use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::new_block;

/// A block with inline comments, and who made it.
struct Page {
    store: Store,
    user: String,
    container: Container,
    block: Block,
}

impl Deref for Page {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl Page {
    /// A new page of the test's workspace, of a new user.
    async fn start(test: &TestStore) -> Self {
        let user = common::user(test, "alice").await;
        Self::of(test, &test.workspace_id, &user, ContainerKind::Wiki).await
    }

    /// A new page of a new wiki, or a new entry of a new diary, of the user.
    async fn of(store: &Store, workspace_id: &str, user_id: &str, kind: ContainerKind) -> Self {
        let mut container = Container {
            id: new_id(),
            workspace_id: workspace_id.to_owned(),
            visibility: ContainerVisibility::Private,
            kind,
            title: "Reviewed".to_owned(),
            ..Container::default()
        };
        let created = store.insert_container_with_admin(&mut container, user_id);
        created.await.expect("the container is made");
        let block = if kind == ContainerKind::Diary {
            let fields = json!({"date": "2026-11-22"});
            Block {
                title: "2026-11-22".to_owned(),
                fields: serde_json::from_value(fields).expect("an object"),
                ..new_block(&container.id, "", BlockType::Entry)
            }
        } else {
            new_block(&container.id, "", BlockType::Page)
        };
        let mut blocks = [block];
        common::insert_blocks(store, &mut blocks, user_id).await;
        let [block] = blocks;
        Self {
            store: store.clone(),
            user: user_id.to_owned(),
            container,
            block,
        }
    }

    fn place(&self) -> InlineCommentPlace<'_> {
        InlineCommentPlace {
            workspace_id: &self.container.workspace_id,
            container_id: &self.container.id,
            block_id: &self.block.id,
        }
    }

    /// Begins a thread as the page's user.
    async fn begin(
        &self,
        body: &str,
        mentions: &[&String],
        now: i64,
    ) -> Result<InlineCommentThread, StoreError> {
        begin(self, self.place(), &self.user, (body, mentions), now).await
    }

    async fn thread(&self, body: &str, now: i64) -> InlineCommentThread {
        let begun = self.begin(body, &[], now).await;
        begun.expect("the thread is made")
    }

    async fn reply(
        &self,
        thread: &InlineCommentThread,
        user_id: &str,
        body: &str,
        now: i64,
    ) -> Result<InlineCommentMessage, StoreError> {
        let new = message(body);
        self.add_inline_comment_message(self.place(), &thread.id, user_id, &new, now)
            .await
    }

    async fn edit(
        &self,
        message: &InlineCommentMessage,
        user_id: &str,
        body: &str,
        now: i64,
    ) -> Result<InlineCommentMessage, StoreError> {
        let patch = InlineCommentMessagePatch {
            body: body.to_owned(),
            mentions: Vec::new(),
        };
        let patch = patch.check_request().expect("valid");
        let of = (&*message.thread_id, &*message.id);
        self.patch_inline_comment_message(self.place(), of, user_id, &patch, now)
            .await
    }

    async fn delete(&self, message: &InlineCommentMessage, now: i64) {
        let of = (&*message.thread_id, &*message.id);
        let deleted = self.delete_inline_comment_message(self.place(), of, now);
        assert!(deleted.await.expect("asked"), "the message is deleted");
    }

    async fn mark(
        &self,
        thread: &InlineCommentThread,
        status: InlineCommentStatus,
        user_id: &str,
        now: i64,
    ) -> InlineCommentThread {
        let place = self.place();
        let marked = self.set_inline_comment_thread_status(place, &thread.id, status, user_id, now);
        marked.await.expect("the thread is marked")
    }

    async fn listed(&self, filter: InlineCommentStatusFilter) -> Vec<InlineCommentThread> {
        let place = self.place();
        let listed = self.list_inline_comment_threads(place.workspace_id, place.block_id, filter);
        listed.await.expect("listed")
    }

    async fn found(&self, thread: &InlineCommentThread) -> Option<InlineCommentThread> {
        let place = self.place();
        let found = self.get_inline_comment_thread(place.workspace_id, place.block_id, &thread.id);
        found.await.expect("read")
    }

    /// Asserts how many threads and messages the organization has.
    async fn holds(&self, expected: (i64, i64), what: &str) {
        let threads = self.count_rows("inline_comment_threads").await;
        let messages = self.count_rows("inline_comment_messages").await;
        let held = (threads.expect("counted"), messages.expect("counted"));
        assert_eq!(held, expected, "{what}");
    }

    /// Stores so many more threads of the page, without a message, past what refuses them.
    async fn more_threads(&self, count: usize) {
        let place = self.place();
        let (ws, container, block) = (place.workspace_id, place.container_id, place.block_id);
        let threads = format!(
            "INSERT INTO inline_comment_threads (id, workspace_id, container_id, block_id, \
             anchor_quote, status, created_by, created_at, updated_at) \
             SELECT gen_random_uuid(), '{ws}', '{container}', '{block}', 'q', 'open', '{}', \
             now(), now() FROM generate_series(1, {count})",
            self.user
        );
        self.stores(threads, count).await;
    }

    /// Stores so many more messages of the thread, past what refuses them.
    async fn more_messages(&self, thread_id: &str, body: &str, count: usize) {
        let messages = format!(
            "INSERT INTO inline_comment_messages (id, thread_id, author_id, body, created_at) \
             SELECT gen_random_uuid(), '{thread_id}', '{}', '{body}', now() \
             FROM generate_series(1, {count})",
            self.user
        );
        self.stores(messages, count).await;
    }

    /// Runs the statement, which is to change so many rows.
    async fn stores(&self, statement: String, count: usize) {
        let count = u64::try_from(count).expect("a count");
        assert_eq!(run(self, statement).await, count, "the rows it changes");
    }
}

/// Begins a thread at the place, as the user, that says the body and mentions the users.
async fn begin(
    store: &Store,
    place: InlineCommentPlace<'_>,
    user_id: &str,
    (body, mentions): (&str, &[&String]),
    now: i64,
) -> Result<InlineCommentThread, StoreError> {
    let new = NewInlineCommentThread {
        anchor_quote: "anchored excerpt".to_owned(),
        body: body.to_owned(),
        mentions: mentions.iter().map(|&id| id.clone()).collect(),
        anchor: None,
    };
    let new = new.check_request().expect("a valid request");
    let begun = store.create_inline_comment_thread(place, user_id, &new, now);
    begun.await
}

fn message(body: &str) -> CheckedInlineCommentMessage {
    let message = NewInlineCommentMessage {
        body: body.to_owned(),
        mentions: Vec::new(),
    };
    message.check_request().expect("valid")
}

fn refused<T: std::fmt::Debug>(answer: Result<T, StoreError>, what: &str) {
    match answer {
        Err(StoreError::Refused(_)) => {}
        other => panic!("{what} is refused: {other:?}"),
    }
}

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
    let begun = begin(
        store,
        place,
        user_id,
        ("tenancy inline comment", &[]),
        10_000,
    );
    begun.await.expect("inline comment thread seeded");
}

#[tokio::test]
async fn inline_comment_crud_and_status_filtering() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let bob = common::user(&test, "bob").await;
    let thread = page.thread("First note", 1_000).await;
    let made = (thread.status, thread.messages.len());
    assert_eq!(made, (InlineCommentStatus::Open, 1));

    let reply = page.reply(&thread, &bob, "Looks good", 2_000).await;
    let reply = reply.expect("reply added");
    let edited = page.edit(&reply, &bob, "Looks great", 3_000).await;
    let edited = edited.expect("reply edited");
    assert_eq!(
        (&*edited.body, edited.edited_at),
        ("Looks great", Some(3_000))
    );

    let state =
        |thread: InlineCommentThread| (thread.status, thread.resolved_by, thread.resolved_at);
    let (open, resolved) = (InlineCommentStatus::Open, InlineCommentStatus::Resolved);
    let marked = page.mark(&thread, resolved, &page.user, 4_000).await;
    let by_alice = (resolved, Some(page.user.clone()), Some(4_000));
    assert_eq!(state(marked), by_alice);
    assert_eq!(page.listed(InlineCommentStatusFilter::Open).await, []);
    let listed = page.listed(InlineCommentStatusFilter::Resolved).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    let marked = page.mark(&thread, open, &bob, 5_000).await;
    assert_eq!(state(marked), (open, None, None), "reopened");
}

#[tokio::test]
async fn inline_comment_deleting_last_message_removes_empty_thread() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let bob = common::user(&test, "bob").await;
    let thread = page.thread("First", 1_000).await;
    let reply = page.reply(&thread, &bob, "Second", 2_000).await;
    page.delete(&reply.expect("reply added"), 3_000).await;
    let left = page.found(&thread).await.expect("the thread is there");
    assert_eq!(left.messages.len(), 1, "{left:?}");
    page.delete(&thread.messages[0], 4_000).await;
    assert_eq!(page.found(&thread).await, None, "it is empty");
}

#[tokio::test]
async fn inline_comment_enforces_thread_and_message_limits() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let first = page.thread("first", 1_000).await;
    page.more_threads(INLINE_COMMENT_THREADS_PER_BLOCK_MAX - 1)
        .await;
    refused(page.begin("301st", &[], 2_000).await, "301st thread");
    let more = INLINE_COMMENT_MESSAGES_PER_THREAD_MAX - 1;
    page.more_messages(&first.id, "m", more).await;
    let past = page.reply(&first, &page.user, "101st", 3_000).await;
    refused(past, "101st message");
}

#[tokio::test]
async fn inline_comment_mentions_notify_shared_only_and_exclude_personal_and_diary() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let bob = common::user(&test, "bob").await;
    let carol = common::user(&test, "carol").await;
    let begun = page.begin("Ping @bob and @alice", &[&carol], 5_000).await;
    begun.expect("thread created");
    let due = test.due_notification_events(10_000, 20).await;
    let due = due.expect("due events").into_iter();
    let mut told: Vec<String> = due.map(|event| event.recipient_id).collect();
    told.sort();
    let mut expected = [bob.clone(), carol];
    expected.sort();
    assert_eq!(told, expected, "by handle, by id, and not the author");

    // Diary container inside personal space must never enqueue notification_outbox rows.
    let (own, ws) = common::in_own_space(&test, &page.user).await;
    let entry = Page::of(&own, &ws, &page.user, ContainerKind::Diary).await;
    let begun = entry.begin("note @bob", &[&bob], 6_000).await;
    begun.expect("direct store call");
    let queued = own.count_rows("notification_outbox").await;
    assert_eq!(queued.expect("counted"), 0, "nothing leaves a diary");
}

#[tokio::test]
async fn inline_comments_handle_account_erasure() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let leaver = common::user(&test, "leaver").await;
    let said = ("comment from leaver", &[][..]);
    let thread = begin(&test, page.place(), &leaver, said, 2_000).await;
    let thread = thread.expect("thread created");
    let resolved = InlineCommentStatus::Resolved;
    page.mark(&thread, resolved, &leaver, 3_000).await;
    erase(&test, &leaver, Erasing::AtOnce, 4_000).await;

    let after = page.found(&thread).await;
    let after = after.expect("shared thread preserved");
    let of_whom = (after.created_by, after.resolved_by, after.resolved_at);
    assert_eq!(of_whom, (None, None, Some(3_000)));
    let message = &after.messages[0];
    let said = (message.author_id.as_ref(), &*message.body);
    assert_eq!(said, (None, "comment from leaver"));
}

#[tokio::test]
async fn inline_comments_removed_by_workspace_purge() {
    let test = common::setup().await;
    let owner = common::user(&test, "purge-owner").await;
    let workspace = Workspace {
        id: new_id(),
        title: "Ephemeral".to_owned(),
        ..Workspace::default()
    };
    let created = test.create_named_workspace(&workspace, &owner).await;
    created.expect("extra workspace");
    let (ws, role) = (&workspace.id, WorkspaceRole::Admin);
    let added = test.add_workspace_member(ws, &owner, role).await;
    added.expect("owner joins extra workspace");
    let page = Page::of(&test, ws, &owner, ContainerKind::Wiki).await;
    page.thread("in it", 1_000).await;
    page.holds((1, 1), "before").await;
    let trashed = test.trash_workspace(ws, &owner).await;
    assert_eq!(trashed.expect("trashed"), WorkspaceTrashing::Done);
    test.purge_workspace(ws, i64::MAX).await.expect("purged");
    page.holds((0, 0), "purged").await;
}

/// A thread goes to the trash with its page, or with the wiki the page is on, and comes
/// back with it, messages and all; it goes for good when the page does.
#[tokio::test]
async fn inline_comment_threads_come_back_from_the_trash_and_go_with_their_block() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let (wiki, block, user) = (&page.container.id, &page.block.id, &page.user);
    let made = page.thread("kept", 1_000).await;
    let comes_back = async |what: &str| {
        let listed = page.listed(InlineCommentStatusFilter::All).await;
        let ids: Vec<_> = listed.iter().map(|thread| &thread.id).collect();
        assert_eq!(ids, [&made.id], "{what}");
        assert_eq!(listed[0].messages.len(), 1, "{what}: its message too");
    };
    test.delete_block(block, user).await.expect("trashed");
    test.undelete_block(block, user).await.expect("restored");
    comes_back("with its page").await;
    test.delete_container(wiki, user).await.expect("trashed");
    let restored = test.undelete_container(wiki, user).await;
    restored.expect("restored");
    comes_back("with its wiki").await;

    test.delete_block(block, user).await.expect("trashed");
    test.purge_trash(i64::MAX).await.expect("trash emptied");
    page.holds((0, 0), "gone for good").await;
}

/// The threads of one block hold so many messages, and so much text, together: what
/// lists them answers with stays bounded however many threads and replies there are.
#[tokio::test]
async fn inline_comment_threads_of_a_block_hold_a_bounded_budget() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let first = page.thread("x", 1_000).await;
    let reply = async |length: usize| {
        let body = "b".repeat(length);
        page.reply(&first, &page.user, &body, 2_000).await
    };

    // Another thread holds long messages, past its own hundred: what counts is the block's.
    let long = INLINE_COMMENT_BODY_MAX_CHARS;
    let held_long = INLINE_COMMENT_CHARS_PER_BLOCK_MAX / long - 2;
    page.more_threads(1).await;
    let listed = page.listed(InlineCommentStatusFilter::All).await;
    let other = listed.iter().find(|thread| thread.id != first.id);
    let other = &other.expect("another thread").id;
    page.more_messages(other, &"a".repeat(long), held_long)
        .await;
    let room = INLINE_COMMENT_CHARS_PER_BLOCK_MAX - 1 - held_long * long;
    assert!(room > long && room - long < long, "{room}");
    reply(long).await.expect("within the budget");
    refused(reply(room - long + 1).await, "past the budget");
    reply(room - long).await.expect("up to the budget");
    let (message, user) = (&first.messages[0], &page.user);
    let longer = page.edit(message, user, "xy", 3_000).await;
    refused(longer, "an edit past the budget");
    let same = page.edit(message, user, "y", 3_000).await;
    same.expect("an edit fits in place of what it replaces");

    // Short messages up to the count, three of them the first thread's: no thread more.
    let long = format!("DELETE FROM inline_comment_messages WHERE thread_id = '{other}'");
    page.stores(long, held_long).await;
    let short = INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX - 3;
    page.more_messages(other, "c", short).await;
    refused(page.begin("x", &[], 4_000).await, "past the count");
}

/// An edit of a message tells only the users it names that the text before did not:
/// fixing a typo tells nobody again.
#[tokio::test]
async fn an_edited_inline_comment_tells_only_who_it_names_anew() {
    let test = common::setup().await;
    let page = Page::start(&test).await;
    let bob = common::user(&test, "bob").await;
    let carol = common::user(&test, "carol").await;
    let thread = page.thread("Ping @bob", 5_000).await;
    let noted = async || {
        let told = "SELECT recipient_id::text || ':' || seq::text \
                    FROM notification_outbox ORDER BY 1";
        read(&test, told).await
    };
    let of_bob = format!("{bob}:5000");
    assert_eq!(noted().await, [&*of_bob]);
    let (message, body) = (&thread.messages[0], "Ping @bob and @carol");
    let edited = page.edit(message, &page.user, body, 6_000).await;
    edited.expect("edited");
    let mut told = [of_bob, format!("{carol}:6000")];
    told.sort();
    assert_eq!(noted().await, told, "carol is named anew");
}
