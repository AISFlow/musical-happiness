//! Cards that repeat: completing one makes the next in the same write, once; the next
//! starts not done, due one period on in the completer's day, with its tasks unchecked;
//! only a board with a rule of done that names a due date property lets a card repeat,
//! and a template does not. The next card shows the completed one's files.

use std::num::NonZeroU32;
use std::ops::Deref;

use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, Body, BodyChange, CardEventKind,
    CardPropertyDefinition, Container, ContainerPatch, ContainerVisibility, DoneWhen, DuplicateAs,
    FileRecord, PropertyColor, PropertyOption, PropertyType, UserSettingsPatch, new_id,
};
use fvoci_store::{BlockFilter, Paging, Previews, Store, StoreError};
use serde_json::{Value, json};

use crate::common::{self, TestStore};
use crate::rows::new_block;

/// 2027-01-15 12:00 UTC: the 16th already at UTC+14.
const NOON: i64 = 1_800_014_400_000;

/// 2024-01-01 12:00 UTC, before every due date of the chains.
const NEW_YEAR: i64 = 1_704_110_400_000;

pub(crate) const STATUS: &str = "status";
pub(crate) const DUE: &str = "due";
pub(crate) const TODO: &str = "todo";
const DOING: &str = "doing";
const DONE: &str = "done";

pub(crate) fn status() -> CardPropertyDefinition {
    CardPropertyDefinition {
        options: vec![
            PropertyOption::new(DONE.to_owned(), "Done", PropertyColor::Green),
            PropertyOption::new(TODO.to_owned(), "Todo", PropertyColor::Gray),
            PropertyOption::new(DOING.to_owned(), "Doing", PropertyColor::Blue),
        ],
        ..CardPropertyDefinition::new(STATUS.to_owned(), "Status".to_owned(), PropertyType::Select)
    }
}

/// The rule of done of the boards: a status whose `done` is done.
pub(crate) fn done_rule() -> DoneWhen {
    DoneWhen {
        property_id: STATUS.to_owned(),
        option_ids: vec![DONE.to_owned()],
    }
}

pub(crate) async fn set(store: &Store, card: &Block, patch: &BlockPatch, user_id: &str) -> Block {
    let patched = store.patch_block(&card.id, patch, user_id).await;
    patched.expect("the card is changed")
}

/// A board on which the cards of its user repeat: a status whose `done` is done, and a
/// due date it names.
struct Chores {
    test: TestStore,
    user: String,
    board: String,
}

impl Deref for Chores {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Chores {
    /// A new board, in a store where it is `now`.
    async fn start(now: i64) -> Self {
        let test = common::setup().await;
        test.clock().set_source(move || now);
        let user = common::user(&test, "gardener").await;
        let board = board_ruled(&test, &user, Some(done_rule()), Some(DUE)).await;
        Self { test, user, board }
    }

    async fn save(&self, mut card: Block) -> Result<Block, StoreError> {
        let saved = self.insert_block(&mut card, &self.user).await;
        saved.map(|()| card)
    }

    /// Stores a card of the board with the values, that repeats by the rule.
    async fn card(&self, properties: &Value, recurrence: &Value) -> Block {
        self.save(card_on(&self.board, properties, recurrence))
            .await
            .expect("the card is stored")
    }

    /// A card doing, due on the 15th, that repeats weekly, with a task done and an icon.
    async fn chore(&self) -> Block {
        let properties = json!({STATUS: DOING, DUE: {"from": "2027-01-15"}});
        let mut card = card_on(&self.board, &properties, &weekly());
        card.body = Some(task_done("the fern"));
        card.fields.insert("icon".to_owned(), json!("🌿"));
        self.save(card).await.expect("the card is stored")
    }

    async fn set(&self, card: &Block, patch: &BlockPatch) -> Block {
        set(self, card, patch, &self.user).await
    }

    async fn complete(&self, card: &Block) -> Block {
        self.set(card, &values(json!({ STATUS: DONE }))).await
    }

    /// The card the completed one names as its next.
    async fn next_of(&self, completed: &Block) -> Block {
        let id = completed.fields["recurredTo"].as_str().expect("named");
        self.stored(id).await
    }

    async fn stored(&self, card_id: &str) -> Block {
        self.get_block(card_id).await.expect("the card is there")
    }

    /// Asserts how many cards the board has.
    async fn has_cards(&self, count: usize) {
        let filter = BlockFilter::container(&self.board);
        let listed = self.get_listed_blocks(&filter, Previews::Without).await;
        let listed = listed.expect("the cards are listed").into_iter();
        let cards = listed.filter(|listed| listed.block.block_type == BlockType::Card);
        assert_eq!(cards.count(), count, "the cards of the board");
    }
}

/// A board of the status and the due date, `done_when` as the rule of done and `due` as
/// the due date it names.
async fn board_ruled(
    store: &Store,
    user_id: &str,
    done_when: Option<DoneWhen>,
    due: Option<&str>,
) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: common::workspace_of(store, &[user_id]).await,
        visibility: ContainerVisibility::Open,
        title: "chores".to_owned(),
        card_properties: vec![
            status(),
            CardPropertyDefinition::new(DUE, "Due", PropertyType::Date),
        ],
        done_when,
        due_date_property_id: due.map(str::to_owned),
        ..Container::default()
    };
    let stored = store.insert_container(&mut board, user_id).await;
    stored.expect("the board is stored");
    board.id
}

fn card_on(board_id: &str, properties: &Value, recurrence: &Value) -> Block {
    let fields = json!({ "properties": properties, "recurrence": recurrence });
    Block {
        title: "water the plants".to_owned(),
        fields: serde_json::from_value(fields).expect("an object"),
        ..new_block(board_id, "", BlockType::Card)
    }
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn task_done(text: &str) -> Body {
    Body::from_stored(json!({"type": "doc", "content": [
        {"type": "taskList", "content": [
            {"type": "taskItem", "attrs": {"checked": true}, "content": [paragraph(text)]}
        ]}
    ]}))
}

/// How many tasks the body of the card has, and how many of them are done.
fn tasks(card: &Block) -> (u32, u32) {
    let tasks = card.body.as_ref().expect("a body").tasks();
    (tasks.total, tasks.done)
}

/// A card that repeats every `unit` from its due date, with what `more` says.
fn every(unit: &str, more: &Value) -> Value {
    let mut rule = json!({"every": 1, "unit": unit, "anchor": "due"});
    for (key, value) in more.as_object().expect("an object") {
        rule[key.as_str()] = value.clone();
    }
    rule
}

fn weekly() -> Value {
    every("week", &json!({}))
}

/// A change of the card's values.
fn values(values: Value) -> BlockPatch {
    let mut patch = BlockPatch::default();
    patch.property_changes.updated = serde_json::from_value(values).expect("an object");
    patch
}

fn due(day: &str) -> BlockPatch {
    values(json!({DUE: {"from": day}}))
}

/// The patch, with a change of one of the card's fields.
fn with(mut patch: BlockPatch, field: &str, value: Value) -> BlockPatch {
    patch.updated_fields.insert(field.to_owned(), value);
    patch
}

fn repeating(rule: Value) -> BlockPatch {
    with(BlockPatch::default(), "recurrence", rule)
}

fn renamed() -> BlockPatch {
    BlockPatch {
        title: Some("water the ferns".to_owned()),
        ..BlockPatch::default()
    }
}

/// The next card of a card that repeats keeps the completed card's two-way links, and
/// the cards they name link back to it as to every card that links them.
#[tokio::test]
async fn the_next_card_is_linked_back_from_the_cards_its_two_way_links_name() {
    let test = Chores::start(NOON).await;
    let user = &test.user;
    let chores = test.get_container(&test.board).await.expect("the board");
    let (to_plants, to_chores) = (new_id(), new_id());
    let mut plants = Container {
        id: new_id(),
        workspace_id: chores.workspace_id,
        visibility: ContainerVisibility::Open,
        title: "plants".to_owned(),
        ..Container::default()
    };
    let stored = test.insert_container(&mut plants, user).await;
    stored.expect("the board is stored");
    let mut paired = CardPropertyDefinition::new(&to_plants, "Plants", PropertyType::Relation);
    paired.paired_board_id = Some(plants.id.clone());
    paired.paired_property_id = Some(to_chores.clone());
    let pairing = ContainerPatch {
        updated_card_properties: vec![paired],
        ..ContainerPatch::default()
    };
    let paired = test.patch_container_syncing_relations(&test.board, &pairing, user, None);
    paired.await.expect("the boards are paired");
    let fern = new_block(&plants.id, "", BlockType::Card);
    let fern = test.save(fern).await.expect("the plant is stored");
    let card = test.chore().await;
    let patch = async |patch: &BlockPatch| {
        let patched = test.patch_block_renumbering(&card.id, patch, user, None);
        patched.await.expect("the chore is changed").0
    };
    patch(&values(json!({&to_plants: [{"card": fern.id}]}))).await;

    let completed = patch(&values(json!({ STATUS: DONE }))).await;
    let next = test.next_of(&completed).await;
    let linked = |card: &Block, property: &str| -> Vec<String> {
        let links = &card.fields["properties"][property];
        let links = links.as_array().expect("links").iter();
        let mut links: Vec<String> = links
            .map(|link| link["card"].as_str().expect("a card").to_owned())
            .collect();
        links.sort_unstable();
        links
    };
    let links = linked(&next, &to_plants);
    assert_eq!(links, [&*fern.id], "the next card links the fern too");
    let mut both = [card.id.as_str(), next.id.as_str()];
    both.sort_unstable();
    let back = linked(&test.stored(&fern.id).await, &to_chores);
    assert_eq!(back, both, "the fern links back to the chore and its next");
}

#[tokio::test]
async fn completing_a_card_that_repeats_makes_the_next_one() {
    let test = Chores::start(NOON).await;
    let card = test.chore().await;
    let completed = test.complete(&card).await;
    assert!(!completed.fields.contains_key("recurrence"), "handed on");
    let stored = test.stored(&card.id).await;
    for named in [&completed, &stored] {
        let number = &named.fields["recurredToNumber"];
        assert_eq!(*number, json!(2), "the next card's number too");
    }
    let next = test.next_of(&completed).await;
    assert_eq!(next.title, card.title);
    assert_eq!(next.parent_id, card.parent_id);
    assert_eq!(next.created_by, test.user);
    assert_eq!(next.number, Some(2), "a card of its own");
    // As it was before it was done, due a week on, counted from the due date of the first
    // card; and, with its own place on the board, it has nothing else: no next card named.
    let fields = json!({
        "order": next.fields["order"],
        "icon": "🌿",
        "properties": {STATUS: DOING, DUE: {"from": "2027-01-22"}},
        "recurrence": every("week", &json!({"from": "2027-01-15"})),
    });
    assert_eq!(json!(next.fields), fields);
    assert_eq!((tasks(&next), tasks(&card)), ((1, 0), (1, 1)));

    // The completion is one change of the card; the next card was made.
    let lines = async |card: &Block| {
        let paging = Paging {
            page: 0,
            per_page: NonZeroU32::new(100).expect("a page size"),
        };
        let lines = test.card_events(&card.id, paging).await.expect("read");
        let lines = lines.into_iter().map(|line| (line.kind, line.actor_id));
        lines.collect::<Vec<_>>()
    };
    let by_user = |kind: CardEventKind| (kind, Some(test.user.clone()));
    let created = by_user(CardEventKind::Created);
    let changed = by_user(CardEventKind::Property);
    assert_eq!(lines(&card).await, [changed, created.clone()]);
    assert_eq!(lines(&next).await, [created]);
}

/// The next cards of a chain are counted from the due date of its first: a chain from
/// the 31st keeps the ends of the months, and one from the 29th of February comes back
/// to it in a leap year.
#[tokio::test]
async fn a_chain_of_next_cards_keeps_the_end_of_the_month_and_the_29th_of_february() {
    let test = Chores::start(NEW_YEAR).await;
    let of_months = ["2026-02-28", "2026-03-31", "2026-04-30", "2026-05-31"];
    let of_years = ["2025-02-28", "2026-02-28", "2027-02-28", "2028-02-29"];
    for (unit, first, dues) in [
        ("month", "2026-01-31", of_months),
        ("year", "2024-02-29", of_years),
    ] {
        let begun = with(due(first), "recurrence", every(unit, &json!({})));
        let mut card = test.set(&test.chore().await, &begun).await;
        assert_eq!(card.fields["recurrence"].get("from"), None, "the first");
        for due in dues {
            card = test.next_of(&test.complete(&card).await).await;
            let is_due = &card.fields["properties"][DUE];
            assert_eq!(*is_due, json!({ "from": due }), "{unit}");
            assert_eq!(card.fields["recurrence"]["from"], json!(first));
        }
    }
}

/// The first date of a chain stays through any change but of how the card repeats or
/// of its due date, and an undone completion gives it back.
#[tokio::test]
async fn a_chain_starts_anew_when_how_the_card_repeats_or_its_due_date_changes() {
    let test = Chores::start(NOON).await;
    let first = test.complete(&test.chore().await).await;
    let second = test.next_of(&first).await;
    let chained = every("week", &json!({"from": "2027-01-15"}));
    assert_eq!(second.fields["recurrence"], chained);
    for patch in [renamed(), repeating(weekly())] {
        let kept = test.set(&second, &patch).await;
        assert_eq!(kept.fields["recurrence"], chained, "{patch:?}");
    }

    let done = test.complete(&second).await;
    let third = test.next_of(&done).await;
    let doing = values(json!({ STATUS: DOING }));
    let undo = with(doing, "recurrence", chained.clone());
    let undone = test.set(&done, &undo).await;
    assert_eq!(undone.fields["recurrence"], chained, "given back");
    let moved = test.set(&undone, &due("2027-02-01")).await;
    assert_eq!(moved.fields["recurrence"], weekly(), "a new due date");
    let fortnightly = |more: &Value| {
        let mut rule = every("week", more);
        rule["every"] = json!(2);
        rule
    };
    let patch = repeating(fortnightly(&json!({"from": "2027-01-15"})));
    let changed = test.set(&third, &patch).await;
    let anew = fortnightly(&json!({}));
    assert_eq!(changed.fields["recurrence"], anew, "a new rule");
}

/// A card done already makes no other next card, whatever else is changed on it.
#[tokio::test]
async fn a_done_card_changed_again_makes_no_other_next_card() {
    let test = Chores::start(NOON).await;
    let completed = test.complete(&test.chore().await).await;
    let done = values(json!({ STATUS: DONE }));
    for patch in [renamed(), done, due("2027-02-01")] {
        let changed = test.set(&completed, &patch).await;
        assert_eq!(changed.fields["recurredTo"], completed.fields["recurredTo"]);
        assert!(!changed.fields.contains_key("recurrence"), "{patch:?}");
    }
    test.has_cards(2).await;
}

#[tokio::test]
async fn a_card_completed_reopened_and_completed_again_has_one_next_card() {
    let test = Chores::start(NOON).await;
    let card = test.chore().await;
    let first = test.complete(&card).await;
    test.set(&card, &values(json!({ STATUS: TODO }))).await;
    let again = test.complete(&card).await;
    test.has_cards(2).await;
    assert_eq!(again.fields["recurredTo"], first.fields["recurredTo"]);
}

#[tokio::test]
async fn a_completion_undone_and_done_again_makes_a_fresh_next_card() {
    let test = Chores::start(NOON).await;
    let card = test.chore().await;
    let first_next = test.next_of(&test.complete(&card).await).await;
    // The undo: the status and the recurrence back, the next card gone.
    let doing = values(json!({ STATUS: DOING }));
    let undone = test.set(&card, &with(doing, "recurrence", weekly())).await;
    let is_named = undone.fields.contains_key("recurredTo");
    assert!(!is_named, "set again, it repeats anew");
    let deleted = test.delete_block(&first_next.id, &test.user).await;
    deleted.expect("the next card goes");
    let second_next = test.next_of(&test.complete(&card).await).await;
    assert_ne!(second_next.id, first_next.id);
    test.has_cards(2).await;
}

#[tokio::test]
async fn the_next_card_is_due_after_the_completers_today() {
    let test = Chores::start(NOON).await;
    let zone = json!({"timeZone": "Pacific/Kiritimati"});
    let zone = UserSettingsPatch::from_members(zone.as_object().expect("members"));
    let zone = zone.expect("a change of the settings");
    let changed = test.patch_user_settings(&test.user, &zone).await;
    changed.expect("the zone is set");
    let daily_from_done = every("day", &json!({"anchor": "done"}));
    let card = test.chore().await;
    test.set(&card, &repeating(daily_from_done)).await;
    let next = test.next_of(&test.complete(&card).await).await;
    // Noon UTC on the 15th is the 16th at UTC+14: the day after is the 17th.
    let is_due = &next.fields["properties"][DUE];
    assert_eq!(*is_due, json!({"from": "2027-01-17"}));
}

#[tokio::test]
async fn a_card_repeats_only_on_a_board_with_rules_and_never_as_a_template() {
    let test = Chores::start(NOON).await;
    let refused = |answer: Result<Block, StoreError>, what: &str| match answer {
        Err(StoreError::InvalidBlock {
            source: BlockError::RecurrenceNeedsBoardRules,
            ..
        }) => {}
        other => panic!("{what}: {other:?}"),
    };
    // A date property it falls back to, without naming it, is not enough.
    for (done_when, due, what) in [
        (Some(done_rule()), None, "no due date named"),
        (None, Some(DUE), "no rule of done"),
    ] {
        let board = board_ruled(&test, &test.user, done_when, due).await;
        let mut card = card_on(&board, &json!({}), &weekly());
        refused(test.save(card.clone()).await, what);
        card.fields.remove("recurrence");
        let card = test.save(card).await.expect("one that does not repeat");
        let weekly = repeating(weekly());
        let patched = test.patch_block(&card.id, &weekly, &test.user).await;
        refused(patched, what);
    }

    // A template keeps how it repeats, and makes no next card.
    let template = test.chore().await;
    let make_template = with(BlockPatch::default(), "isTemplate", json!(true));
    test.set(&template, &make_template).await;
    let completed = test.complete(&template).await;
    assert!(!completed.fields.contains_key("recurredTo"));
    assert_eq!(completed.fields["recurrence"], weekly());
    test.has_cards(1).await;
}

#[tokio::test]
async fn a_copy_repeats_anew_and_the_server_alone_names_the_next_card() {
    let test = Chores::start(NOON).await;
    let card = test.chore().await;
    let completed = test.complete(&card).await;
    let copy = DuplicateAs::Copy;
    let copies = common::duplicate_card(&test, &test.board, &card.id, &test.user, copy);
    let copies = copies.await.expect("the completed card is copied");
    let is_named = copies[0].fields.contains_key("recurredTo");
    assert!(!is_named, "a copy names no next card");
    // What a write sends as the next card is not written.
    let forged = with(BlockPatch::default(), "recurredTo", json!(new_id()));
    let kept = test.set(&card, &forged).await;
    assert_eq!(kept.fields["recurredTo"], completed.fields["recurredTo"]);
}

/// The next card's body shows the completed card's files, of the same board: they stay
/// while it shows them, also once the completed card is gone for good.
#[tokio::test]
async fn the_files_of_the_next_body_outlive_the_completed_card() {
    let test = Chores::start(NOON).await;
    let board = &test.board;
    let file = FileRecord {
        id: new_id(),
        container_id: board.clone(),
        stored_name: "7fern.png".to_owned(),
        path: format!("boards/{board}/7fern.png"),
        created_at: 1,
        ..FileRecord::default()
    };
    test.save_file_record(&file).await.expect("the file");
    let body = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "image", "attrs": {"fileId": "7fern.png"}}
    ]}));
    let mut card = card_on(board, &json!({ STATUS: TODO }), &weekly());
    card.body = Some(body.clone());
    let card = test.save(card).await.expect("the card is stored");
    let next = test.next_of(&test.complete(&card).await).await;
    assert_eq!(next.body.as_ref(), Some(&body));

    let trashed = test.delete_block(&card.id, &test.user).await;
    trashed.expect("the completed card is trashed");
    let system = test.system();
    let purged = system.purge_trash(i64::MAX).await;
    purged.expect("the trash is emptied");
    let collected = system.collect_unreferenced_files(i64::MAX).await;
    let collected = collected.expect("the unreferenced files are collected");
    assert_eq!(collected.len(), 0, "the next card keeps it: {collected:?}");
    assert_eq!(test.stored(&next.id).await.body, Some(body));
}

/// `advance_due` mode advances the same card's due date (preserving range length and
/// month-end chains), resets the done-rule property to the board's first open option,
/// unchecks body tasks, spawns zero extra cards, and stops cleanly past `until`.
#[tokio::test]
async fn advance_due_updates_same_card_in_place_and_respects_until() {
    let test = Chores::start(NEW_YEAR).await;
    let advancing = json!({"until": "2026-03-31", "mode": "advance_due"});
    let mut rule = every("month", &advancing);
    let range =
        |status: &str, from: &str, to: &str| json!({STATUS: status, DUE: {"from": from, "to": to}});
    let mut card = card_on(
        &test.board,
        &range(DOING, "2026-01-31", "2026-02-02"),
        &rule,
    );
    card.body = Some(task_done("reconcile"));
    let mut card = test.save(card).await.expect("stored");
    let id = card.id.clone();
    rule["from"] = json!("2026-01-31");
    // Jan 31..Feb 2 -> Feb 28..Mar 2 (2-day span preserved), reset to TODO; then Mar 31..Apr 2
    // (the chain from Jan 31 restores the 31st!).
    for (from, to) in [("2026-02-28", "2026-03-02"), ("2026-03-31", "2026-04-02")] {
        card = test.complete(&card).await;
        assert_eq!(card.id, id, "the same card");
        assert!(!card.fields.contains_key("recurredTo"), "{from}");
        assert_eq!(card.fields["properties"], range(TODO, from, to));
        assert_eq!(card.fields["recurrence"], rule, "{from}");
        assert_eq!(tasks(&card), (1, 0), "tasks reset on in-place advance");
        test.has_cards(1).await;
    }

    // 3rd completion: Apr 30 exceeds until=2026-03-31 -> stays done, recurrence cleared.
    let finished = test.complete(&card).await;
    assert_eq!(finished.fields["properties"][STATUS], json!(DONE));
    assert!(!finished.fields.contains_key("recurrence"));
    assert!(!finished.fields.contains_key("recurredTo"));
    test.has_cards(1).await;
}

/// The task items a completion that advanced a card in place unchecked come back with its
/// undo (`restore_tasks_before_completion`) while the body is as the completion left it:
/// not for a card never completed, nor of another board, nor a second time, nor once the
/// body was written since, which stays as it was written.
#[tokio::test]
async fn the_tasks_a_completion_unchecked_come_back_while_its_body_is_as_it_left_it() {
    let test = Chores::start(NEW_YEAR).await;
    let advancing = every("month", &json!({"mode": "advance_due"}));
    let card = test.chore().await;
    let card = test.set(&card, &repeating(advancing)).await;
    let restore = async |board: &str| {
        let restored = test.restore_tasks_before_completion(board, &card.id, &test.user);
        restored.await.expect("asked")
    };
    assert!(!restore(&test.board).await, "never completed");

    let done = test.complete(&card).await;
    let advanced = json!({"from": "2027-02-15"});
    assert_eq!(done.fields["properties"][DUE], advanced);
    assert_eq!(tasks(&done).1, 0, "the completion unchecks them");
    assert!(!restore(&new_id()).await, "of another board");
    assert!(restore(&test.board).await, "as the completion left it");
    let restored = test.stored(&card.id).await;
    assert_eq!(restored.body, card.body, "the tasks are checked again");
    let is_due = &restored.fields["properties"][DUE];
    assert_eq!(*is_due, advanced, "the values are the revert's own");
    assert!(!restore(&test.board).await, "a second time");

    let again = test.complete(&restored).await;
    assert_eq!(tasks(&again).1, 0);
    let mut typed = again.body.as_ref().expect("a body").document().0.clone();
    let content = typed["content"].as_array_mut().expect("blocks");
    content.push(paragraph("since"));
    let writing = BlockPatch {
        body: BodyChange::Set(Body::from_stored(typed)),
        ..BlockPatch::default()
    };
    let written = test.set(&again, &writing).await;
    assert!(!restore(&test.board).await, "written since");
    let stays = test.stored(&card.id).await.body;
    assert_eq!(stays, written.body, "what was written stays");
}

/// The undo of a completion that advanced a card in place gives back its due date before,
/// a date of its chain: the chain is kept, so that completing the card again (the redo)
/// advances it to the date it was advanced to, not a step from the date given back. A
/// due date off the chain starts it anew.
#[tokio::test]
async fn a_due_date_given_back_onto_its_chain_keeps_the_chain() {
    let test = Chores::start(NEW_YEAR).await;
    let rule = every("month", &json!({"mode": "advance_due"}));
    let mut chain = rule.clone();
    chain["from"] = json!("2026-01-31");
    let to_do = |day: &str| json!({STATUS: TODO, DUE: {"from": day}});
    let card = test.card(&to_do("2026-01-31"), &rule).await;
    let first = test.complete(&card).await;
    let second = test.complete(&first).await;
    assert_eq!(second.fields["properties"], to_do("2026-03-31"));

    // Undone: the due date and the status before.
    let undone = test.set(&second, &values(to_do("2026-02-28"))).await;
    assert_eq!(undone.fields["properties"], to_do("2026-02-28"));
    assert_eq!(undone.fields["recurrence"], chain, "the chain is kept");
    // Redone: the 31st of March again, not the 28th.
    let redone = test.complete(&undone).await;
    assert_eq!(redone.fields["properties"], to_do("2026-03-31"));
    assert_eq!(redone.fields["recurrence"], chain);
    // A date off the chain starts it anew from that date.
    let moved = test.set(&redone, &due("2026-04-15")).await;
    assert_eq!(moved.fields["recurrence"], rule);
}

/// Weekly `byWeekday` rules step across selected days and `spawn_next` stops cleanly when
/// the next occurrence would exceed `until`.
#[tokio::test]
async fn by_weekday_and_until_stop_spawn_next_cleanly() {
    let test = Chores::start(NEW_YEAR).await;
    let days = json!(["mon", "wed"]);
    let rule = every("week", &json!({"byWeekday": days, "until": "2026-04-08"}));
    // Mon 2026-04-06 -> spawns Wed 2026-04-08 (inclusive of until).
    let monday = json!({STATUS: TODO, DUE: {"from": "2026-04-06"}});
    let monday = test.card(&monday, &rule).await;
    let wednesday = test.next_of(&test.complete(&monday).await).await;
    let is_due = &wednesday.fields["properties"][DUE];
    assert_eq!(*is_due, json!({"from": "2026-04-08"}));
    assert_eq!(wednesday.fields["recurrence"]["byWeekday"], days);
    // Wed 2026-04-08 -> Mon 2026-04-13 > until 2026-04-08 -> series ends, no 3rd card.
    let done = test.complete(&wednesday).await;
    assert!(!done.fields.contains_key("recurrence"));
    assert!(!done.fields.contains_key("recurredTo"));
    test.has_cards(2).await;
}
