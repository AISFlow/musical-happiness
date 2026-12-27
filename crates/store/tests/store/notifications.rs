//! Whom a write may be told to, and what a person was told: the list a write of a
//! block puts its rows on in its own transaction, what the worker takes off it, and
//! the bounds a person's notifications are kept within.

use std::time::Duration;

use fvoci_model::{
    Block, BlockType, Body, CardPropertyDefinition, Container, ContainerVisibility,
    NotificationKind, PropertyType, Workspace, new_id,
};
use fvoci_store::testing::{millis_sql, time_sql};
use fvoci_store::{
    Making, NotificationEvent, NotificationLimits, NotificationReader, Paging, Store,
    StoredNotification, Told, WorkspaceTrashing,
};
use serde_json::{Value, json};

use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::users;

/// A time by which every row is due.
const LATER: i64 = i64::MAX;
/// An hour, and no cap anybody reaches.
const LIMITS: NotificationLimits = NotificationLimits {
    same_within_millis: 3_600_000,
    most_made_by_one: 1000,
    made_within_millis: 3_600_000,
    most_of_a_person: 1000,
};

/// The identifier of a notification that was made.
fn made(told: Told) -> String {
    match told {
        Told::Made(id) => id,
        other => panic!("a notification was to be made: {other:?}"),
    }
}

fn mentioning(user_id: &str) -> Option<Body> {
    Body::parse(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "mention", "attrs": {"userId": user_id}}]},
    ]}))
    .expect("a document")
}

fn card(board_id: &str, body: Option<Body>) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: "A card".to_owned(),
        body,
        ..Block::default()
    }
}

/// The card with these values of its board's properties.
fn with(mut card: Block, properties: Value) -> Block {
    card.fields.insert("properties".to_owned(), properties);
    card
}

/// The user, reading with a session made by a password.
fn reader(user_id: &str) -> NotificationReader<'_> {
    NotificationReader {
        user_id,
        making: Making::with_password(),
    }
}

fn sorted<T: Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort();
    items
}

/// A board of a new workspace, who writes on it, and somebody else of the organization
/// whom the writer names.
struct Desk {
    test: TestStore,
    board: String,
    writer: String,
    named: String,
}

impl std::ops::Deref for Desk {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Desk {
    async fn start() -> Self {
        let test = common::setup().await;
        let [writer, named] = users(&test, ["writer", "named"]).await;
        let board = Self::board_by(&test, &writer).await;
        Self {
            test,
            board,
            writer,
            named,
        }
    }

    /// A board of a workspace of its own.
    async fn board_by(store: &Store, writer: &str) -> String {
        let workspace = common::workspace(store).await;
        let mut boards = common::create_test_boards(store, &workspace, writer, 1).await;
        boards.remove(0).id
    }

    async fn write(&self, block: &Block, by: &str) {
        let written = self.insert_block(&mut block.clone(), by).await;
        written.expect("the block is written");
    }

    /// The writer writes a card on the board that names the named one.
    async fn name(&self, board_id: &str) -> Block {
        let block = card(board_id, mentioning(&self.named));
        self.write(&block, &self.writer).await;
        block
    }

    /// The rows that wait to be told, whenever they are due.
    async fn events(&self) -> Vec<NotificationEvent> {
        let events = self.due_notification_events(LATER, 1000).await;
        events.expect("the list is read")
    }

    /// The one row that waits.
    async fn event(&self) -> NotificationEvent {
        let mut events = self.events().await;
        assert_eq!(events.len(), 1, "{events:?}");
        events.remove(0)
    }

    /// Whom the rows are to be told to and of what, sorted; the rows are taken off.
    async fn take_noted(&self) -> Vec<(String, NotificationKind)> {
        let mut noted = Vec::new();
        for event in self.events().await {
            let dropped = self.drop_notification_event(&event).await;
            assert!(dropped.expect("asked"), "taken off");
            noted.push((event.recipient_id, event.kind));
        }
        sorted(noted)
    }

    async fn tell(&self, event: &NotificationEvent, at: i64, limits: NotificationLimits) -> Told {
        self.tell_of(event, at, limits).await.expect("asked")
    }

    /// What the user was told, the newest first.
    async fn told(&self, user_id: &str) -> Vec<StoredNotification> {
        let all = Paging {
            page: 0,
            per_page: std::num::NonZeroU32::new(1000).expect("a page size"),
        };
        let told = self.notifications_of_user(reader(user_id), all).await;
        told.expect("the notifications are read")
    }

    /// The blocks the named one was told of, sorted.
    async fn told_of(&self) -> Vec<String> {
        let told = self.told(&self.named).await.into_iter();
        sorted(told.map(|told| told.block_id))
    }

    /// The organization a notification the user read was of; `None` when they have none.
    async fn read(&self, user_id: &str, id: &str, at: i64) -> Option<String> {
        let read = self.read_notification(reader(user_id), id, at).await;
        read.expect("asked")
    }

    /// The identifiers of the watchers of a block, sorted.
    async fn watchers(&self, block_id: &str) -> Vec<String> {
        let subscribers = self.get_subscribers_for_block(block_id).await;
        let subscribers = subscribers.expect("the subscribers are read");
        sorted(subscribers.into_iter().map(|watcher| watcher.user_id))
    }

    /// The row noted when `by` takes the mention out of the body of `card` and puts it
    /// back.
    async fn name_again(&self, card: &Block, by: &str) -> NotificationEvent {
        for body in [None, mentioning(&self.named)] {
            let again = Block {
                body,
                ..card.clone()
            };
            self.write(&again, by).await;
        }
        self.event().await
    }
}

/// A write that names somebody puts one row on the list, with the write: a write
/// that fails leaves none. The same noted again before it was worked off moves the
/// row on, and whoever read it before takes nothing off and tells nobody.
#[tokio::test]
async fn a_write_notes_whom_it_names_with_itself_and_a_row_noted_again_is_not_taken_off() {
    let test = Desk::start().await;
    let (board, writer, named) = (&test.board, &test.writer, &test.named);

    // Two cards in one write, the second on no board: nothing is stored, nor noted.
    let mut both = [board, &new_id()].map(|board| card(board, mentioning(named)));
    let refused = test.insert_blocks(&mut both, writer).await;
    refused.expect_err("a card on no board");
    assert_eq!(test.events().await, [], "nothing of a write that failed");

    let block = test.name(board).await;
    let first = test.event().await;
    let expected = NotificationEvent {
        recipient_id: named.clone(),
        kind: NotificationKind::Mention,
        source_id: block.id.clone(),
        block_id: block.id.clone(),
        container_id: board.clone(),
        actor_id: writer.clone(),
        attempts: 0,
        ..first.clone()
    };
    assert_eq!(first, expected);
    // The writer names themself: nobody is told of their own doing.
    test.write(&card(board, mentioning(writer)), writer).await;
    assert_eq!(test.event().await, first, "nothing of one's own");

    // Out of the body and in again, before the row was worked off.
    let again = test.name_again(&block, writer).await;
    assert!(again.seq > first.seq, "moved on: {again:?}");
    let told = test.tell(&first, 10, LIMITS).await;
    assert_eq!(told, Told::NotedAgain, "read before it was noted again");
    let dropped = test.drop_notification_event(&first).await;
    assert!(!dropped.expect("asked"));
    assert_eq!(test.event().await, again, "the row stays as it is");
    assert_eq!(test.told(named).await, []);

    // A row that could not be worked off waits, and counts its tries.
    let failed = test.notification_event_failed(&again, 500).await;
    failed.expect("noted");
    let due_now = test.due_notification_events(499, 10).await.expect("read");
    assert_eq!(due_now, [], "not due before its time");
    let waited = test.due_notification_events(500, 10).await.expect("read");
    let [waited] = &waited[..] else {
        panic!("one row: {waited:?}");
    };
    assert_eq!((waited.attempts, waited.seq), (1, again.seq));

    let id = made(test.tell(waited, 1000, LIMITS).await);
    assert_eq!(test.events().await, [], "taken off with the telling");
    let theirs = test.told(named).await;
    let theirs: Vec<_> = theirs
        .iter()
        .map(|told| (&told.id, told.created_at, told.read_at))
        .collect();
    assert_eq!(theirs, [(&id, 1000, None)]);
}

/// What happens to one card, of one kind, within an hour of the first of it joins the
/// first's line: counted, by the latest, and unread again; the same person doing the
/// same in the same place again (a mention taken out and put back) is counted once.
/// After the hour, or of another card, it is a line of its own.
#[tokio::test]
async fn what_happens_to_one_card_within_the_hour_is_one_line_that_counts_it() {
    let test = Desk::start().await;
    let (writer, named) = (&test.writer, &test.named);
    let third = common::user(&test, "third").await;
    let block = test.name(&test.board).await;
    let event = test.event().await;
    let hour = LIMITS.same_within_millis;
    let start = 10 * hour;
    let id = made(test.tell(&event, start, LIMITS).await);
    let read = test.read(named, &id, start + 1).await;
    assert_eq!(read, Some(event.org_id), "of the organization it is of");
    let line = async || {
        let told = test.told(named).await;
        let [line] = &told[..] else {
            panic!("one line: {told:?}");
        };
        assert_eq!((&line.id, line.created_at), (&id, start));
        let by = line.actor_id.clone();
        (line.times, line.people, by, line.updated_at, line.read_at)
    };

    // Out of the body and in again, by the writer and then by a third.
    let again = test.name_again(&block, writer).await;
    let counted = test.tell(&again, start + 10, LIMITS).await;
    assert_eq!(counted, Told::Counted(id.clone()), "it was counted");
    let as_it_was = (1, 1, writer.clone(), start, Some(start + 1));
    assert_eq!(line().await, as_it_was, "and read");
    let within = test.name_again(&block, &third).await;
    let joined = test.tell(&within, start + hour - 1, LIMITS).await;
    assert_eq!(joined, Told::Joined(id.clone()), "within the hour");
    assert_eq!(test.events().await, [], "the rows are taken off");
    let twice_by_two = (2, 2, third, start + hour - 1, None);
    assert_eq!(line().await, twice_by_two, "and unread again");

    let after = test.name_again(&block, writer).await;
    let next = made(test.tell(&after, start + hour, LIMITS).await);
    test.name(&test.board).await;
    let of_other = test.event().await;
    let another = made(test.tell(&of_other, start + hour, LIMITS).await);
    let ids = test.told(named).await.into_iter().map(|told| told.id);
    let expected = sorted([id, next, another]);
    assert_eq!(sorted(ids), expected, "an hour later, and another card");
}

/// One person makes so many lines for another within the hour and no more; past that,
/// what they do makes none, what somebody else does still does, and after the hour
/// theirs does again.
#[tokio::test]
async fn one_person_makes_so_many_lines_for_another_within_the_hour() {
    let test = Desk::start().await;
    let writer = &test.writer;
    let third = &common::user(&test, "third").await;
    let two = NotificationLimits {
        most_made_by_one: 2,
        ..LIMITS
    };
    let hour = two.made_within_millis;
    for (by, at, is_told) in [
        (writer, hour, true),
        (writer, hour + 1, true),
        (writer, hour + 2, false),
        (third, hour + 3, true),
        (writer, 2 * hour + 1, true),
    ] {
        test.write(&card(&test.board, mentioning(&test.named)), by)
            .await;
        let told = test.tell(&test.event().await, at, two).await;
        assert_eq!(matches!(told, Told::Made(_)), is_told, "{at}: {told:?}");
        assert!(is_told || told == Told::OverTheLimit, "{at}: {told:?}");
        assert_eq!(test.events().await, [], "and the row is taken off");
    }
    assert_eq!(test.told(&test.named).await.len(), 4);
}

/// A comment on the card.
fn comment_on(card: &Block, body: Option<Body>) -> Block {
    Block {
        id: new_id(),
        container_id: card.container_id.clone(),
        parent_id: card.id.clone(),
        block_type: BlockType::Comment,
        body,
        ..Block::default()
    }
}

/// A new comment notes the watchers of its card but its writer and those it names; who
/// writes a card, comments on it or is given it watches it, and nobody watches by a
/// write that tells nobody.
#[tokio::test]
async fn a_comment_notes_the_watchers_of_its_card_and_writing_makes_a_watcher() {
    let test = Desk::start().await;
    let (writer, named) = (&test.writer, &test.named);
    let third = common::user(&test, "third").await;
    let mut unheard = card(&test.board, None);
    let nobody = test.telling_nobody();
    let stored = nobody.insert_block(&mut unheard, writer).await;
    stored.expect("a card stored telling nobody");
    assert_eq!(test.watchers(&unheard.id).await, [""; 0]);

    let block = card(&test.board, None);
    test.write(&block, writer).await;
    let its_writer = std::slice::from_ref(writer);
    assert_eq!(test.watchers(&block.id).await, its_writer);
    let first = comment_on(&block, None);
    test.write(&first, named).await;
    let event = test.event().await;
    assert_eq!((&event.source_id, &event.actor_id), (&first.id, named));
    let of_the_comment = (writer.clone(), NotificationKind::Comment);
    assert_eq!(test.take_noted().await, [of_the_comment]);
    let both = sorted([writer.clone(), named.clone()]);
    assert_eq!(test.watchers(&block.id).await, both, "and who commented");

    // The third comments and names the writer: the writer is told of the mention
    // alone, the other watcher of the comment.
    let second = comment_on(&block, mentioning(writer));
    test.write(&second, &third).await;
    for event in test.events().await {
        assert_eq!(event.source_id, second.id);
    }
    let expected = sorted([
        (writer.clone(), NotificationKind::Mention),
        (named.clone(), NotificationKind::Comment),
    ]);
    assert_eq!(test.take_noted().await, expected);
}

/// A person has so many notifications and no more: past it the oldest go, those that
/// were read before those that were not. And those read long ago are forgotten.
#[tokio::test]
async fn a_person_keeps_the_newest_and_the_unread_and_what_was_read_long_ago_is_forgotten() {
    let test = Desk::start().await;
    let named = &test.named;
    let few = NotificationLimits {
        most_of_a_person: 3,
        ..LIMITS
    };
    let org = Some(test.org_id.clone());
    // Tells the user of a new card that names them.
    let tell_of_a_card = async |user_id: &str, at: i64| {
        let block = card(&test.board, mentioning(user_id));
        test.write(&block, &test.writer).await;
        made(test.tell(&test.event().await, at, few).await)
    };
    // Somebody else has two, the oldest of all and read: nothing of theirs goes
    // for what the other is told.
    let other = common::user(&test, "other").await;
    for at in [1, 2] {
        let id = tell_of_a_card(&other, at).await;
        assert_eq!(test.read(&other, &id, at + 1).await, org);
    }
    // Five, one after another, each of another card; the second and the fourth are
    // read as they come.
    let mut made = Vec::new();
    for (at, is_read, expected) in [
        (100, false, &[0][..]),
        (200, true, &[1, 0]),
        (300, false, &[2, 1, 0]),
        // Past three: the one that was read goes, older ones that were not stay.
        (400, true, &[3, 2, 0]),
        // The fourth was read, and goes before the first.
        (500, false, &[4, 2, 0]),
    ] {
        let id = tell_of_a_card(named, at).await;
        if is_read {
            assert_eq!(test.read(named, &id, at + 1).await, org);
        }
        made.push(id);
        let held = test.told(named).await.into_iter().map(|told| told.id);
        let expected: Vec<String> = expected.iter().map(|&nth| made[nth].clone()).collect();
        assert_eq!(held.collect::<Vec<_>>(), expected, "after {at}");
    }
    let theirs = test.told(&other).await.len();
    assert_eq!(theirs, 2, "the other's are as they were");
    let not_theirs = test.read(&test.writer, &made[4], 1000).await;
    assert_eq!(not_theirs, None, "the writer has no such notification");

    let unread = test.unread_notifications_of_user(reader(named)).await;
    assert_eq!(unread.expect("counted"), 3);
    // All whose latest happened by 300 are read at 2000; the newest stays unread.
    let read = test.read_notifications_of_user(reader(named), 300, 2000);
    let read = read.await.expect("read").into_iter();
    let two = (test.org_id.clone(), 2);
    assert_eq!(read.collect::<Vec<_>>(), [two], "of the one organization");
    for (before, forgotten, what) in [
        (4, 2, "the other's, read at 2 and 3"),
        (2000, 0, "read at 2000, and not before it"),
        (2001, 2, "the two read at 2000"),
    ] {
        let forgot = test.forget_read_notifications(before).await;
        assert_eq!(forgot.expect("asked"), forgotten, "{what}");
    }
    let left = test.told(named).await;
    let left: Vec<_> = left.iter().map(|told| (&told.id, told.read_at)).collect();
    assert_eq!(left, [(&made[4], None)], "the unread is kept however old");
}

/// A board whose cards are given to people by its properties.
async fn board_that_gives(test: &Desk) -> String {
    let properties = [
        ("owner", "Owner", PropertyType::Person),
        ("helpers", "Helpers", PropertyType::MultiPerson),
        ("note", "Note", PropertyType::Text),
    ];
    let properties = properties.map(|(id, name, kind)| CardPropertyDefinition::new(id, name, kind));
    let mut board = Container {
        id: new_id(),
        workspace_id: common::workspace(test).await,
        visibility: ContainerVisibility::Open,
        created_by: test.writer.clone(),
        card_properties: properties.into(),
        ..Container::default()
    };
    let stored = test.insert_container(&mut board, &test.writer).await;
    stored.expect("the board is stored");
    board.id
}

/// A handle that tells nobody notes nothing; and a card given to somebody, by a
/// person property of its board, is noted as that, once for each person it takes.
#[tokio::test]
async fn a_card_given_is_noted_for_whom_it_takes_and_a_quiet_handle_notes_nothing() {
    let test = Desk::start().await;
    let (writer, named) = (&test.writer, &test.named);
    let other = common::user(&test, "other").await;
    let board = board_that_gives(&test).await;
    // A text that is somebody's identifier gives the card to nobody.
    let given = json!({"owner": named, "helpers": [other, writer], "note": other});
    let mut unheard = with(card(&board, None), given.clone());
    let nobody = test.telling_nobody();
    let stored = nobody.insert_block(&mut unheard, writer).await;
    stored.expect("the card is stored telling nobody");
    assert_eq!(test.events().await, [], "it notes nothing");

    let block = with(card(&board, None), given);
    test.write(&block, writer).await;
    let given = [named, &other].map(|to| (to.clone(), NotificationKind::Assignment));
    let noted = test.take_noted().await;
    assert_eq!(noted, sorted(given), "whom it takes, but for the writer");
    // Written again with the same people, and one fewer: nobody is new.
    let same = with(block, json!({"owner": named, "helpers": [writer]}));
    test.write(&same, writer).await;
    assert_eq!(test.events().await, [], "nobody it had not taken already");
}

/// A quiet write, as its writer asked, notes nobody to be told, and makes its writer
/// alone a watcher of what it writes new: of a card, and of the card a comment is on.
/// Who is given a card by somebody else is no watcher of it until the server tells
/// them of it (`watch_given`); who gives it to themselves is one at once.
#[tokio::test]
async fn a_quiet_write_tells_nobody_and_its_writer_alone_watches_what_it_writes() {
    let test = Desk::start().await;
    let (writer, named) = (&test.writer, &test.named);
    let other = common::user(&test, "other").await;
    let board = board_that_gives(&test).await;
    let quietly = async |block: &Block, by: &str| {
        let written = test.quietly().insert_block(&mut block.clone(), by).await;
        written.expect("the block is written quietly");
        assert_eq!(test.events().await, [], "nobody is noted");
    };

    let copy = with(card(&board, mentioning(named)), json!({"owner": other}));
    quietly(&copy, writer).await;
    let its_writer = std::slice::from_ref(writer);
    assert_eq!(test.watchers(&copy.id).await, its_writer);
    quietly(&comment_on(&copy, mentioning(&other)), named).await;
    let both = sorted([writer.clone(), named.clone()]);
    assert_eq!(test.watchers(&copy.id).await, both, "and who commented");
    // Given to somebody new, quietly: they are noted of nothing.
    quietly(&with(copy, json!({"owner": named})), writer).await;

    // Given aloud by its writer to somebody else: noted, and a watcher once told.
    let mut aloud = card(&board, None);
    let nobody = test.telling_nobody();
    let stored = nobody.insert_block(&mut aloud, writer).await;
    stored.expect("a card nobody watches");
    let aloud = with(aloud, json!({"owner": other}));
    test.write(&aloud, writer).await;
    let assigned = (other.clone(), NotificationKind::Assignment);
    assert_eq!(test.take_noted().await, [assigned]);
    assert_eq!(test.watchers(&aloud.id).await, [""; 0]);
    let watching = test.watch_given(&aloud.id, &other).await;
    watching.expect("made a watcher");
    let who_was_told = std::slice::from_ref(&other);
    assert_eq!(test.watchers(&aloud.id).await, who_was_told);

    // Given by its writer to themselves: a watcher at once, of nothing noted.
    let aloud = with(aloud, json!({"owner": writer}));
    test.write(&aloud, writer).await;
    assert_eq!(test.events().await, []);
    let both = sorted([writer.clone(), other]);
    assert_eq!(test.watchers(&aloud.id).await, both);
}

/// What goes for good takes with it what people were told of it, and what they were
/// still to be told: of a card deleted long enough ago when the trash is emptied, and
/// of every card of a board that goes. A card still in the trash keeps its
/// notifications, and so does one on another board.
#[tokio::test]
async fn what_goes_for_good_takes_what_was_told_of_it() {
    let test = Desk::start().await;
    let (board, writer) = (&test.board, &test.writer);
    let elsewhere = &Desk::board_by(&test, writer).await;
    let mut told_of = Vec::new();
    for on in [board, board, board, elsewhere] {
        told_of.push(test.name(on).await);
        made(test.tell(&test.event().await, 1, LIMITS).await);
    }
    let [purged, trashed, kept, other] = &told_of[..] else {
        unreachable!("four cards");
    };
    let waiting = test.name(board).await;
    test.event().await;

    for card in [&waiting, purged] {
        common::delete_blocks(&test, std::slice::from_ref(card), writer).await;
    }
    let deleted = test.get_deleted_block(&purged.id).await;
    let deleted = deleted.expect("in the trash").block.deleted_at;
    let deleted_at = deleted.expect("deletion time");
    let now = || {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        i64::try_from(since.expect("after 1970").as_millis()).expect("milliseconds")
    };
    while now() <= deleted_at {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    common::delete_blocks(&test, std::slice::from_ref(trashed), writer).await;
    let emptied = test.purge_trash(deleted_at + 1).await;
    emptied.expect("the trash is emptied of what went first");
    let expected = sorted([trashed, kept, other].map(|card| card.id.clone()));
    assert_eq!(test.told_of().await, expected, "but for what was purged");
    assert_eq!(test.events().await, [], "nor is to be told");

    let deleted = test.delete_container(board, writer).await;
    deleted.expect("the board is deleted");
    assert_eq!(test.told_of().await, expected, "a board in the trash");
    let emptied = test.purge_trash(i64::MAX).await;
    emptied.expect("the trash is emptied");
    let others = std::slice::from_ref(&other.id);
    assert_eq!(test.told_of().await, others, "but for the other board's");
}

/// Purging a workspace removes its boards and the blocks they leave behind
/// (`remove_what_they_left`), forgetting both settled notifications and waiting outbox
/// rows of that workspace while leaving another workspace's notifications intact.
#[tokio::test]
async fn purging_a_workspace_forgets_what_was_told_of_its_boards() {
    let test = Desk::start().await;
    let writer = &test.writer;
    for statement in [
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{writer}'"),
        format!("UPDATE users SET is_admin = true WHERE id = '{writer}'"),
    ] {
        run(&test, statement).await;
    }
    let doomed = Workspace {
        id: new_id(),
        title: "Doomed".to_owned(),
        ..Workspace::default()
    };
    let created = test.create_named_workspace(&doomed, writer).await;
    created.expect("the workspace is made");
    let mut boards = common::create_test_boards(&test, &doomed.id, writer, 1).await;
    let doomed_board = boards.remove(0).id;
    let kept = test.name(&test.board).await;
    made(test.tell(&test.event().await, 1, LIMITS).await);
    let settled = test.name(&doomed_board).await;
    made(test.tell(&test.event().await, 1, LIMITS).await);
    test.name(&doomed_board).await;
    test.event().await;
    let both = sorted([kept.id.clone(), settled.id]);
    assert_eq!(test.told_of().await, both);

    let trashed = test.trash_workspace(&doomed.id, writer).await;
    assert_eq!(trashed.expect("asked"), WorkspaceTrashing::Done);
    let purged = test.purge_workspace(&doomed.id, i64::MAX).await;
    purged.expect("purged");
    assert_eq!(test.told_of().await, [kept.id], "the kept workspace's");
    assert_eq!(test.events().await, [], "waiting outbox row is gone");
}

/// The worker's handle reaches every organization: a row of one is joined to a line of
/// that organization alone, never to the line another (here the person's own space)
/// keeps of the same card, kind and person, which stays as it was.
#[tokio::test]
async fn a_row_joins_no_line_of_another_organization() {
    let test = Desk::start().await;
    let named = &test.named;
    test.name(&test.board).await;
    let event = test.event().await;
    let system = test.system();
    // The person's own space.
    let own = format!("SELECT id::text FROM organizations WHERE owner_id = '{named}'");
    let other_org = read(&system, own).await.remove(0);
    let start = 10 * LIMITS.same_within_millis;
    let (theirs, container, before) = (new_id(), new_id(), start - 1);
    let at = time_sql(before);
    let line = format!(
        "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
         container_id, created_at, updated_at, times, doers, counted, read_at) VALUES \
         ('{theirs}', '{other_org}', '{}', '{}', '{}', '{}', \
         '{container}', {at}, {at}, 1, '[]', '[]', NULL)",
        event.recipient_id,
        event.kind.as_str(),
        event.source_id,
        event.block_id,
    );
    run(&system.for_org(&other_org).expect("an identifier"), line).await;

    let id = made(system.tell_of(&event, start, LIMITS).await.expect("told"));
    assert_ne!(id, theirs, "a line of its own organization");
    let updated_at = millis_sql("updated_at");
    let line_of = async |id: &str| {
        let line = format!(
            "SELECT times::text || ' ' || CAST({updated_at} AS TEXT) || ' ' || org_id::text \
             FROM notifications WHERE id = '{id}'"
        );
        read(&system, line).await
    };
    let as_it_was = format!("1 {before} {other_org}");
    assert_eq!(line_of(&theirs).await, [as_it_was]);
    let ours = format!("1 {start} {}", event.org_id);
    assert_eq!(line_of(&id).await, [ours], "of the row's organization");
}

/// A row a write holds is skipped, not waited for (PostgreSQL): the worker tells nobody
/// of it and leaves it for the next round, which tells once the write is done.
#[tokio::test]
async fn a_row_a_write_holds_is_told_in_the_next_round() {
    let test = Desk::start().await;
    let block = test.name(&test.board).await.id;
    let event = test.event().await;
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    let statement = format!(
        "BEGIN; SELECT source_id FROM notification_outbox WHERE source_id = '{block}' FOR UPDATE"
    );
    let held = sqlx::raw_sql(sqlx::AssertSqlSafe(statement));
    let held = held.execute(&mut holder).await;
    held.expect("the write holds the row");
    let telling = test.tell(&event, 10, LIMITS);
    let told_now = tokio::time::timeout(Duration::from_secs(5), telling).await;
    let told_now = told_now.expect("the held row is skipped, not waited for");
    assert_eq!(told_now, Told::NotedAgain, "nothing is told of it yet");
    assert_eq!(test.event().await, event, "the row stays");
    let let_go = sqlx::raw_sql("ROLLBACK").execute(&mut holder).await;
    let_go.expect("the write lets go");
    made(test.tell(&event, 10, LIMITS).await);
    assert_eq!(test.events().await, [], "taken off with the telling");
    assert_eq!(test.told_of().await, [block]);
}
