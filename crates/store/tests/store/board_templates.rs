//! Integration tests for database card templates (`board_card_templates`), recurring sweep,
//! atomic project unique card IDs (`PREFIX-123`), and deadlock-free two-way board relations.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::future::{self, Ready};

use fvoci_model::board_template::{
    BoardCardTemplate, BoardCardTemplatePatch, CARD_TEMPLATES_PER_BOARD,
    InstantiateCardTemplateRequest, NewBoardCardTemplate, TemplateRecurrence,
    TemplateRecurrenceKind,
};
use fvoci_model::{
    Block, BlockPatch, BlockType, Body, CardPropertyDefinition, Container, ContainerKind,
    ContainerPatch, ContainerVisibility, JsonMap, PropertyChanges, PropertyColor, PropertyOption,
    PropertyType, RelationLink, new_id, relation_link_card,
};
use fvoci_store::{
    BlockFilter, DueCardTemplate, DueRun, Store, StoreError, SweptCard, TEMPLATE_SWEEP_LIMIT,
};
use serde_json::{Value, json};

use crate::calls::waits_for_a_lock;
use crate::common::{self, TestStore};
use crate::rows::new_block;

/// 2026-04-01T00:33:20Z.
const NOW: i64 = 1_775_000_000_000;
/// Monday 2026-04-06 09:00 KST = 2026-04-06T00:00:00Z, in week 15.
const MONDAY: i64 = 1_775_433_600_000;

/// Every day, or a day of each week, at a time of day.
fn every(day: Option<i16>, time: &str, tz: &str) -> TemplateRecurrence {
    let weekly = |_| TemplateRecurrenceKind::Weekly;
    TemplateRecurrence {
        kind: day.map_or(TemplateRecurrenceKind::Daily, weekly),
        day,
        time: time.to_owned(),
        tz: tz.to_owned(),
    }
}

/// A template with a name, the title of its cards, and what their body says.
fn template([name, title_pattern, body_markdown]: [&str; 3]) -> NewBoardCardTemplate {
    NewBoardCardTemplate {
        name: name.to_owned(),
        icon: "📝".to_owned(),
        title_pattern: title_pattern.to_owned(),
        body_markdown: body_markdown.to_owned(),
        ..NewBoardCardTemplate::default()
    }
}

/// Seeds a real `board_card_templates` row (plus a deleted board for trash coverage)
/// for `tenancy_tables` RLS verification.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    board_id: &str,
    user_id: &str,
) {
    let input = NewBoardCardTemplate {
        is_default: true,
        recurrence: Some(every(Some(1), "09:00", "Asia/Seoul")),
        ..template([
            "주간 회의록 틀",
            "주간 회의 {{date}}",
            "## 안건\n- [ ] 점검",
        ])
    };
    let made = store.create_board_card_template(board_id, &input, user_id, NOW);
    made.await.expect("a board card template is stored");
    let gone = common::create_test_boards(store, workspace_id, user_id, 1).await;
    let deleted = store.delete_container(&gone[0].id, user_id).await;
    deleted.expect("board deleted");
}

/// What the sweep is told of each due run here: it makes its card, with the template's
/// body as one paragraph.
fn run_as_written(due: &DueCardTemplate) -> Ready<Result<DueRun, Infallible>> {
    future::ready(Ok(DueRun::Make(simple_body(&due.template.body_markdown))))
}

fn simple_body(markdown: &str) -> Option<Body> {
    let text = json!([{"type": "text", "text": markdown}]);
    let paragraph = json!([{"type": "paragraph", "content": text}]);
    let body = json!({"type": "doc", "content": paragraph});
    (!markdown.trim().is_empty()).then(|| Body::from_stored(body))
}

/// The cards that a sweep of so many runs makes at the time.
async fn sweep(store: &Store, now: i64, most: usize) -> Vec<SweptCard> {
    let system = store.system();
    let swept = system.sweep_due_card_templates(now, most, run_as_written);
    swept.await.expect("swept")
}

/// Somebody with a workspace, whose boards have templates.
struct Maker {
    test: TestStore,
    user: String,
    workspace: String,
}

impl std::ops::Deref for Maker {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Maker {
    async fn start() -> Self {
        let test = common::setup().await;
        let user = common::user(&test, "tpl-owner").await;
        let workspace = common::workspace_of(&test, &[&user]).await;
        Self {
            test,
            user,
            workspace,
        }
    }

    /// Stores a board whose cards have the properties and a number after the prefix.
    async fn board(&self, prefix: Option<&str>, properties: Vec<CardPropertyDefinition>) -> String {
        let place = (&self.store, &*self.workspace, &*self.user);
        stored(place, ContainerKind::Board, prefix, properties).await
    }

    async fn make(
        &self,
        board_id: &str,
        input: &NewBoardCardTemplate,
        at: i64,
    ) -> BoardCardTemplate {
        let made = self.create_board_card_template(board_id, input, &self.user, at);
        made.await.expect("the template is made")
    }

    /// The template as it is stored, if there is one.
    async fn stored(&self, template: &BoardCardTemplate) -> Option<BoardCardTemplate> {
        let stored = self.get_board_card_template(&template.board_id, &template.id);
        stored.await.expect("read")
    }

    /// Changes the relation properties of a board, and of those paired with them: the
    /// board, and those.
    async fn relate(&self, board_id: &str, patch: &ContainerPatch) -> (Container, Vec<Container>) {
        let changed = self.patch_container_syncing_relations(board_id, patch, &self.user, None);
        let (board, paired, _) = changed.await.expect("the relations change");
        (board, paired)
    }
}

async fn stored(
    (store, workspace_id, user_id): (&Store, &str, &str),
    kind: ContainerKind,
    prefix: Option<&str>,
    card_properties: Vec<CardPropertyDefinition>,
) -> String {
    let mut container = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind,
        title: "Sweep".to_owned(),
        card_id_prefix: prefix.map(str::to_owned),
        card_properties,
        ..Container::default()
    };
    let stored = store.insert_container_with_admin(&mut container, user_id);
    stored.await.expect("stored");
    container.id
}

#[tokio::test]
async fn card_templates_crud_default_and_non_board_trigger() {
    let maker = Maker::start().await;
    let [status, open] = [new_id(), new_id()];
    let options = vec![PropertyOption::new(&open, "Open", PropertyColor::Green)];
    let property = CardPropertyDefinition {
        options,
        ..CardPropertyDefinition::new(status.clone(), "Status", PropertyType::Select)
    };
    let board = maker.board(Some("LAB"), vec![property]).await;
    let of_status = JsonMap::from_iter([(status.clone(), json!(open))]);
    let standup = "Standup {{date}} ({{week}})";
    let standup = NewBoardCardTemplate {
        default_properties: of_status,
        is_default: true,
        ..template(["Weekly Standup", standup, "## Agenda\n- Updates"])
    };
    let first = maker.make(&board, &standup, NOW).await;
    let begins = (first.is_default, first.next_run_at);
    assert_eq!(begins, (true, None), "non-recurring has no next_run_at");

    // Making a second template default clears the first atomically.
    let bug = NewBoardCardTemplate {
        is_default: true,
        ..template(["Bug Report", "Bug {{date}}", "## Repro"])
    };
    let second = maker.make(&board, &bug, NOW + 1000).await;
    let listed = maker.list_board_card_templates(&board).await;
    let listed = listed.expect("list").into_iter();
    let listed: Vec<_> = listed.map(|one| (one.id, one.is_default)).collect();
    let expected = [(second.id.clone(), true), (first.id.clone(), false)];
    assert_eq!(listed, expected, "the default comes first, and is one");

    // Patch template & enable recurrence.
    let patch = BoardCardTemplatePatch {
        name: Some("Weekly Review".to_owned()),
        recurrence: Some(Some(every(None, "09:00", "Asia/Seoul"))),
        ..BoardCardTemplatePatch::default()
    };
    let updated =
        maker.update_board_card_template(&board, &first.id, &patch, &maker.user, NOW + 2000);
    let updated = updated.await.expect("update");
    assert_eq!(updated.name, "Weekly Review", "template renamed");
    assert!(updated.next_run_at.is_some(), "a daily one has a next run");

    let as_it_is = InstantiateCardTemplateRequest::default();
    let made = maker.instantiate_board_card_template(
        &board,
        &first.id,
        &as_it_is,
        simple_body(&first.body_markdown),
        &maker.user,
        MONDAY,
    );
    let (card, _) = made.await.expect("instantiate");
    assert_eq!(card.number, Some(1), "first card receives number 1");
    assert_eq!(card.title, "Standup 2026-04-06 (2026-W15)");
    let values = card.card_values().expect("properties");
    assert_eq!(values.0.get(&status), Some(&json!(open)), "its default");

    let deleted = maker.delete_board_card_template(&board, &second.id).await;
    deleted.expect("delete");
    assert_eq!(maker.stored(&second).await, None, "it is gone");

    let place = (&maker.store, &*maker.workspace, &*maker.user);
    let wiki = stored(place, ContainerKind::Wiki, None, Vec::new()).await;
    let (id, workspace) = (new_id(), &maker.workspace);
    let illegal = format!(
        "INSERT INTO board_card_templates (id, workspace_id, board_id, name, created_at, \
         updated_at) VALUES ('{id}', '{workspace}', '{wiki}', 'illegal', now(), now())"
    );
    let inserted = maker.execute_unchecked(&illegal).await;
    assert!(inserted.is_err(), "non-board trigger rejects a wiki");
}

#[tokio::test]
async fn a_board_has_thirty_card_templates_at_most() {
    let maker = Maker::start().await;
    let board = maker.board(None, Vec::new()).await;
    for index in 0..CARD_TEMPLATES_PER_BOARD {
        let one = template([&format!("Template {index}"), "", ""]);
        maker.make(&board, &one, NOW).await;
    }
    let over = template(["Template 31", "", ""]);
    let over = maker.create_board_card_template(&board, &over, &maker.user, NOW);
    let over = over.await;
    assert!(matches!(over, Err(StoreError::Refused(_))), "{over:?}");
}

#[tokio::test]
async fn recurring_sweep_deterministic_clock_no_double_fire_and_bounded_limit() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let maker = Maker::start().await;
    let board = maker.board(Some("MTG"), Vec::new()).await;
    let weekly = NewBoardCardTemplate {
        recurrence: Some(every(Some(1), "09:00", "Asia/Seoul")),
        ..template([
            "주간 회의록 틀",
            "주간 회의록 {{date}} ({{week}})",
            "## 안건",
        ])
    };
    // Sunday 2026-04-05 12:00 KST.
    let weekly = maker
        .make(&board, &weekly, MONDAY - 21 * 60 * 60 * 1000)
        .await;
    assert_eq!(weekly.next_run_at, Some(MONDAY));

    // 1 ms before scheduled run: nothing fires.
    let before = sweep(&maker, MONDAY - 1, TEMPLATE_SWEEP_LIMIT).await;
    assert_eq!(before.len(), 0);
    // Exactly at Monday 09:00 KST: fires once and advances next_run_at atomically.
    let fired = sweep(&maker, MONDAY, TEMPLATE_SWEEP_LIMIT).await;
    let [SweptCard { card, .. }] = &fired[..] else {
        panic!("one card: {fired:?}");
    };
    assert_eq!(card.title, "주간 회의록 2026-04-06 (2026-W15)");
    assert_eq!((card.number, card.body.is_some()), (Some(1), true));
    let advanced = maker.stored(&weekly).await.expect("exists");
    assert_eq!(advanced.next_run_at, Some(MONDAY + 7 * DAY));
    // Immediate retry at exact same timestamp or 10 seconds later must NOT double-fire.
    for later in [0, 10_000] {
        let again = sweep(&maker, MONDAY + later, TEMPLATE_SWEEP_LIMIT).await;
        assert_eq!(again.len(), 0, "{later} ms later");
    }

    for count in [20, 20, 15] {
        let board = maker.board(None, Vec::new()).await;
        for index in 0..count {
            daily(&maker, &board, (&format!("Daily {index}"), "08:00")).await;
        }
    }
    // The one organization takes half of each tick: 25, 25, the 5 left, then nothing.
    let half = TEMPLATE_SWEEP_LIMIT.div_ceil(2);
    for (tick, made) in [half, half, 5, 0].into_iter().enumerate() {
        let swept = sweep(&maker, MONDAY + 2 * DAY, TEMPLATE_SWEEP_LIMIT).await;
        assert_eq!(swept.len(), made, "tick {tick}");
    }
}

/// A template of the board, `(name, time)`, that runs every day at `time` UTC; it is made
/// on [`MONDAY`].
async fn daily(maker: &Maker, board_id: &str, (name, time): (&str, &str)) -> BoardCardTemplate {
    let daily = NewBoardCardTemplate {
        recurrence: Some(every(None, time, "UTC")),
        ..template([name, "", ""])
    };
    maker.make(board_id, &daily, MONDAY).await
}

/// One sweep takes the due runs round-robin by organization: one organization with more
/// runs due than a sweep takes does not hold up the single run of another, due later,
/// and takes half of a sweep at most when it is alone.
#[tokio::test]
async fn the_sweep_takes_due_runs_round_robin_by_organization() {
    let maker = Maker::start().await;
    let busy = maker.board(None, Vec::new()).await;
    for name in ["Busy 1", "Busy 2", "Busy 3"] {
        daily(&maker, &busy, (name, "08:00")).await;
    }
    let (quiet_org, quiet_ws) = common::organization(&maker, "Quiet").await;
    let quiet = maker.for_org(&quiet_org).expect("the quiet organization");
    let quiet_user = common::user(&quiet, "quiet-owner").await;
    common::works_in(&quiet, &quiet_ws, &quiet_user).await;
    let place = (&quiet, &*quiet_ws, &*quiet_user);
    let board = stored(place, ContainerKind::Board, None, Vec::new()).await;
    let one = NewBoardCardTemplate {
        recurrence: Some(every(None, "08:01", "UTC")),
        ..template(["Quiet", "", ""])
    };
    let made = quiet.create_board_card_template(&board, &one, &quiet_user, MONDAY);
    let late = made.await.expect("made").next_run_at.expect("due");

    let swept = sweep(&maker, late, 2).await;
    assert_eq!(swept.len(), 2, "{swept:?}");
    let orgs: BTreeSet<&str> = swept.iter().map(|card| card.org_id.as_str()).collect();
    assert_eq!(orgs, BTreeSet::from([&*maker.org_id, &*quiet_org]));
    let alone = sweep(&maker, late, 2).await;
    assert_eq!(alone.len(), 1, "two are due, of one of them: {alone:?}");
}

/// A run that a deadlock rolls back stays due, and the next sweep makes its card: a
/// conflict that passes loses no run.
#[tokio::test]
async fn a_run_a_deadlock_rolls_back_stays_due() {
    let maker = Maker::start().await;
    let mut boards = [
        maker.board(None, Vec::new()).await,
        maker.board(None, Vec::new()).await,
    ];
    // The run holds the board its template's links name first, as it sorts first.
    boards.sort();
    let [paired, own] = boards;
    let link = CardPropertyDefinition {
        paired_board_id: Some(paired.clone()),
        ..CardPropertyDefinition::new(new_id(), "Linked", PropertyType::Relation)
    };
    let linking = ContainerPatch {
        updated_card_properties: vec![link],
        ..ContainerPatch::default()
    };
    maker.relate(&own, &linking).await;
    let template = daily(&maker, &own, ("Daily", "08:00")).await;
    let due = template.next_run_at.expect("due");

    let lock =
        |board: &str| format!("SELECT id FROM containers WHERE id = '{board}' FOR NO KEY UPDATE");
    let mut admin = common::connect_past_the_store(&maker.database_connection()).await;
    let held = sqlx::AssertSqlSafe(format!("BEGIN; {}", lock(&own)));
    let held = sqlx::raw_sql(held).execute(&mut admin).await;
    held.expect("the template's board is held");
    let system = maker.system();
    let run = tokio::spawn(async move { sweep(&system, due, TEMPLATE_SWEEP_LIMIT).await });
    waits_for_a_lock(&maker).await;
    // Asked for the board the run holds, the admin closes the circle. Each looks for a
    // deadlock once it has waited `deadlock_timeout` (a second): the run, which has
    // waited 200 ms longer, finds it first, and PostgreSQL ends its transaction.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let circle = sqlx::AssertSqlSafe(format!("{}; COMMIT", lock(&paired)));
    let circle = sqlx::raw_sql(circle).execute(&mut admin).await;
    circle.expect("the admin has it once the run is rolled back, and is done");
    let swept = run.await.expect("the sweep ran");
    assert!(swept.is_empty(), "{swept:?}");
    let kept = maker.stored(&template).await.expect("there");
    assert_eq!(kept.next_run_at, Some(due), "the run stays due");
    let again = sweep(&maker, due, TEMPLATE_SWEEP_LIMIT).await;
    assert_eq!(again.len(), 1, "the next sweep makes the card");
}

#[tokio::test]
async fn atomic_unique_card_ids_concurrent_allocation() {
    let maker = Maker::start().await;
    let board = maker.board(Some("DEV"), Vec::new()).await;
    let mut inserts = Vec::new();
    for _ in 0..12 {
        let (store, user) = (maker.store.clone(), maker.user.clone());
        let mut card = new_block(&board, "", BlockType::Card);
        inserts.push(tokio::spawn(async move {
            let inserted = store.insert_block_renumbering(&mut card, &user).await;
            inserted.expect("concurrent insert succeeds");
            card.number.expect("allocated card number")
        }));
    }
    let mut numbers = Vec::new();
    for insert in inserts {
        numbers.push(insert.await.expect("task joined"));
    }
    numbers.sort_unstable();
    let expected: Vec<u32> = (1..=12).collect();
    assert_eq!(numbers, expected, "each once, without a gap");
    let prefix = maker.board_card_id_prefix(&board).await;
    assert_eq!(prefix.expect("prefix").as_deref(), Some("DEV"));
}

/// The definition of a relation to the cards of a board, and to the property there that it
/// is paired with.
fn relation(id: &str, name: &str, board: &str, paired: Option<&str>) -> CardPropertyDefinition {
    CardPropertyDefinition {
        paired_board_id: Some(board.to_owned()),
        paired_property_id: paired.map(str::to_owned),
        ..CardPropertyDefinition::new(id.to_owned(), name, PropertyType::Relation)
    }
}

/// The patch of a card that links it to the cards alone.
fn link_to(property_id: &str, cards: &[&str]) -> BlockPatch {
    let links = cards
        .iter()
        .map(|card| RelationLink::new(*card).to_value().0);
    let updated = [(property_id.to_owned(), links.collect::<Value>())];
    BlockPatch {
        property_changes: PropertyChanges {
            updated: updated.into_iter().collect(),
            deleted: Vec::new(),
        },
        ..BlockPatch::default()
    }
}

/// The links of a board's cards by the property: the card, and the one it is linked to.
async fn links(store: &Store, board_id: &str, property: &str) -> BTreeSet<(String, String)> {
    let filter = BlockFilter::container(board_id).with_type(BlockType::Card);
    let cards = store.get_blocks(&filter).await.expect("the cards are read");
    let of_card = |card: &Block| {
        let values = card.card_values();
        let linked = values.and_then(|values| values.0.get(property));
        let linked = linked.and_then(Value::as_array).cloned();
        let linked = linked.unwrap_or_default().into_iter();
        let linked = linked.filter_map(|item| relation_link_card(&item).map(str::to_owned));
        linked.map(|to| (card.id.clone(), to)).collect::<Vec<_>>()
    };
    cards.iter().flat_map(of_card).collect()
}

#[tokio::test]
async fn two_way_relations_sync_and_deadlock_free_concurrent_writes() {
    let maker = Maker::start().await;
    let projects = maker.board(None, Vec::new()).await;
    let tasks = maker.board(None, Vec::new()).await;
    let [to_task, to_project] = [new_id(), new_id()];
    let name = (to_task.clone(), "Linked Projects".to_owned());
    let pair = ContainerPatch {
        updated_card_properties: vec![relation(&to_task, "Tasks", &tasks, Some(&to_project))],
        paired_property_names: BTreeMap::from([name]),
        ..ContainerPatch::default()
    };
    let (updated, reciprocals) = maker.relate(&projects, &pair).await;
    assert_eq!(updated.card_properties.len(), 1);
    let [reciprocal] = &reciprocals[..] else {
        panic!("the other board: {reciprocals:?}");
    };
    assert_eq!(reciprocal.id, tasks);
    let back = relation(&to_project, "Linked Projects", &projects, Some(&to_task));
    assert_eq!(reciprocal.card_properties, [back]);

    let mut cards = Vec::new();
    for _ in 0..8 {
        let mut pair = [&projects, &tasks].map(|board| new_block(board, "", BlockType::Card));
        common::insert_blocks(&maker, &mut pair, &maker.user).await;
        cards.push(pair.map(|card| card.id));
    }
    // Each project links its task, while the task links the next project.
    let mut writes = Vec::new();
    for (index, [project, task]) in cards.iter().enumerate() {
        let [next, _] = &cards[(index + 1) % 8];
        for (card, patch) in [
            (project.clone(), link_to(&to_task, &[task])),
            (task.clone(), link_to(&to_project, &[next])),
        ] {
            let (store, user) = (maker.store.clone(), maker.user.clone());
            writes.push(tokio::spawn(async move {
                let written = store.patch_block_renumbering(&card, &patch, &user, None);
                written.await.expect("written without a deadlock");
            }));
        }
    }
    for write in writes {
        write.await.expect("concurrent relation task joined");
    }
    let there = links(&maker, &projects, &to_task).await;
    let back = links(&maker, &tasks, &to_project).await;
    let back = back.into_iter().map(|(task, project)| (project, task));
    assert_eq!(there, back.collect(), "every link has its way back");
    assert!(!there.is_empty(), "the cards are linked");

    let [_, cleared] = &cards[0];
    let clear = link_to(&to_project, &[]);
    let patched = maker.patch_block_renumbering(cleared, &clear, &maker.user, None);
    patched.await.expect("cleared at the task");
    let left = links(&maker, &projects, &to_task).await;
    let is_cleared = left.iter().all(|(_, task)| task != cleared);
    assert!(is_cleared, "reciprocal link cleared: {left:?}");

    let unpair = ContainerPatch {
        updated_card_properties: vec![relation(&to_task, "Tasks", &tasks, None)],
        ..ContainerPatch::default()
    };
    let (_, disconnected) = maker.relate(&projects, &unpair).await;
    let [disconnected] = &disconnected[..] else {
        panic!("the other board: {disconnected:?}");
    };
    let paired = &disconnected.card_properties[0].paired_property_id;
    assert_eq!(*paired, None, "reciprocal pairing cleared");
}
