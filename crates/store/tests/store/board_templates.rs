//! Integration tests for database card templates (`board_card_templates`), recurring sweep,
//! atomic project unique card IDs (`PREFIX-123`), and deadlock-free two-way board relations.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::future::{self, Ready};

use fvoci_model::board_template::{
    BoardCardTemplatePatch, CARD_TEMPLATES_PER_BOARD, InstantiateCardTemplateRequest,
    NewBoardCardTemplate, TemplateRecurrence, TemplateRecurrenceKind,
};
use fvoci_model::{
    Block, BlockPatch, BlockType, Body, CARD_VALUES_FIELD, CardPropertyDefinition, Container,
    ContainerKind, ContainerPatch, ContainerVisibility, JsonMap, PropertyColor, PropertyOption,
    PropertyType, RelationLink, new_id, relation_link_card,
};
use fvoci_store::{DueCardTemplate, DueRun, Store, StoreError, TEMPLATE_SWEEP_LIMIT};
use serde_json::{Value, json};

use crate::common;

/// Seeds a real `board_card_templates` row (plus a deleted board for trash coverage)
/// for `tenancy_tables` RLS verification.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    board_id: &str,
    user_id: &str,
) {
    let input = NewBoardCardTemplate {
        name: "주간 회의록 틀".to_owned(),
        icon: "📝".to_owned(),
        title_pattern: "주간 회의 {{date}}".to_owned(),
        default_properties: JsonMap::new(),
        body_markdown: "## 안건\n- [ ] 점검".to_owned(),
        is_default: true,
        recurrence: Some(TemplateRecurrence {
            kind: TemplateRecurrenceKind::Weekly,
            day: Some(1),
            time: "09:00".to_owned(),
            tz: "Asia/Seoul".to_owned(),
        }),
    };
    store
        .create_board_card_template(board_id, &input, user_id, 1_775_000_000_000)
        .await
        .expect("a board card template is stored for tenancy");
    let gone = common::create_test_boards(store, workspace_id, user_id, 1).await;
    store
        .delete_container(&gone[0].id, user_id)
        .await
        .expect("board deleted");
}

/// What the sweep is told of each due run here: it makes its card, with the template's
/// body as one paragraph.
fn run_as_written(due: &DueCardTemplate) -> Ready<Result<DueRun, Infallible>> {
    future::ready(Ok(DueRun::Make(simple_body(&due.template.body_markdown))))
}

fn simple_body(markdown: &str) -> Option<Body> {
    if markdown.trim().is_empty() {
        return None;
    }
    Some(Body::from_stored(json!({
        "type": "doc",
        "content": [{
            "type": "paragraph",
            "content": [{"type": "text", "text": markdown}]
        }]
    })))
}

#[tokio::test]
async fn card_templates_crud_cap_default_and_non_board_trigger() {
    let test = common::setup().await;
    let user_id = common::user(&test, "tpl-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let status_id = new_id();
    let open_opt = new_id();
    let mut board = Container {
        id: new_id(),
        workspace_id: ws_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Sprint".to_owned(),
        card_id_prefix: Some("LAB".to_owned()),
        card_properties: vec![CardPropertyDefinition {
            id: status_id.clone(),
            name: "Status".to_owned(),
            property_type: PropertyType::Select,
            options: vec![PropertyOption::new(&open_opt, "Open", PropertyColor::Green)],
            ..CardPropertyDefinition::default()
        }],
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &user_id)
        .await
        .expect("board");

    let (first_id, second_id) =
        assert_crud_and_default_switch(&test, &board.id, &user_id, &status_id, &open_opt).await;
    assert_instantiate_and_cap(
        &test, &board.id, &user_id, &first_id, &second_id, &status_id, &open_opt,
    )
    .await;
    assert_non_board_trigger_rejects(&test, &ws_id, &user_id).await;
    test.teardown().await;
}

async fn assert_crud_and_default_switch(
    test: &Store,
    board_id: &str,
    user_id: &str,
    status_id: &str,
    open_opt: &str,
) -> (String, String) {
    let mut default_props = JsonMap::new();
    default_props.insert(status_id.to_owned(), Value::String(open_opt.to_owned()));
    let now = 1_775_000_000_000_i64;
    let first = test
        .create_board_card_template(
            board_id,
            &NewBoardCardTemplate {
                name: "Weekly Standup".to_owned(),
                icon: "🗓️".to_owned(),
                title_pattern: "Standup {{date}} ({{week}})".to_owned(),
                default_properties: default_props,
                body_markdown: "## Agenda\n- Updates".to_owned(),
                is_default: true,
                recurrence: None,
            },
            user_id,
            now,
        )
        .await
        .expect("first template");
    assert!(first.is_default, "first template starts as default");
    assert_eq!(first.next_run_at, None, "non-recurring has no next_run_at");

    // Making a second template default clears the first atomically.
    let second = test
        .create_board_card_template(
            board_id,
            &NewBoardCardTemplate {
                name: "Bug Report".to_owned(),
                icon: "🐛".to_owned(),
                title_pattern: "Bug {{date}}".to_owned(),
                default_properties: JsonMap::new(),
                body_markdown: "## Repro".to_owned(),
                is_default: true,
                recurrence: None,
            },
            user_id,
            now + 1000,
        )
        .await
        .expect("second template");
    let listed = test
        .list_board_card_templates(board_id)
        .await
        .expect("list");
    assert_eq!(listed.len(), 2, "both templates listed");
    assert_eq!(listed[0].id, second.id, "default template comes first");
    assert!(listed[0].is_default, "second template is now default");
    assert!(!listed[1].is_default, "previous default was cleared");

    // Patch template & enable recurrence.
    let updated = test
        .update_board_card_template(
            board_id,
            &first.id,
            &BoardCardTemplatePatch {
                name: Some("Weekly Review".to_owned()),
                recurrence: Some(Some(TemplateRecurrence {
                    kind: TemplateRecurrenceKind::Daily,
                    day: None,
                    time: "09:00".to_owned(),
                    tz: "Asia/Seoul".to_owned(),
                })),
                ..BoardCardTemplatePatch::default()
            },
            user_id,
            now + 2000,
        )
        .await
        .expect("update");
    assert_eq!(updated.name, "Weekly Review", "template renamed");
    assert!(
        updated.next_run_at.is_some(),
        "daily schedule computes next_run_at"
    );
    (first.id, second.id)
}

async fn assert_instantiate_and_cap(
    test: &Store,
    board_id: &str,
    user_id: &str,
    first_id: &str,
    second_id: &str,
    status_id: &str,
    open_opt: &str,
) {
    let now = 1_775_000_000_000_i64;
    let first = test
        .get_board_card_template(board_id, first_id)
        .await
        .expect("get first")
        .expect("exists");
    let (card, _extra) = test
        .instantiate_board_card_template(
            board_id,
            first_id,
            &InstantiateCardTemplateRequest::default(),
            simple_body(&first.body_markdown),
            user_id,
            1_775_433_600_000, // 2026-04-06T00:00:00Z = 2026-04-06 09:00 KST (Mon, W15)
        )
        .await
        .expect("instantiate");
    assert_eq!(card.number, Some(1), "first card receives number 1");
    assert_eq!(
        card.title, "Standup 2026-04-06 (2026-W15)",
        "date and week placeholders expanded"
    );
    assert_eq!(
        card.card_values().and_then(|v| v.0.get(status_id)),
        Some(&Value::String(open_opt.to_owned())),
        "default select property copied to card"
    );

    // Fill up to 30 templates cap, 31st refused.
    for idx in 2..CARD_TEMPLATES_PER_BOARD {
        test.create_board_card_template(
            board_id,
            &NewBoardCardTemplate {
                name: format!("Template {idx}"),
                ..NewBoardCardTemplate::default()
            },
            user_id,
            now + 3000 + i64::try_from(idx).unwrap_or(0),
        )
        .await
        .expect("within cap");
    }
    let over = test
        .create_board_card_template(
            board_id,
            &NewBoardCardTemplate {
                name: "Template 31".to_owned(),
                ..NewBoardCardTemplate::default()
            },
            user_id,
            now + 9000,
        )
        .await;
    assert!(
        matches!(over, Err(StoreError::Refused(_))),
        "31st template exceeds board cap"
    );

    test.delete_board_card_template(board_id, second_id)
        .await
        .expect("delete");
    assert_eq!(
        test.get_board_card_template(board_id, second_id)
            .await
            .expect("get"),
        None,
        "deleted template is gone"
    );
}

async fn assert_non_board_trigger_rejects(test: &Store, ws_id: &str, user_id: &str) {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: ws_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: "Not a board".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, user_id)
        .await
        .expect("wiki");
    let raw_insert = test
        .execute_unchecked(&format!(
            "INSERT INTO board_card_templates (id, workspace_id, board_id, name, created_at, updated_at) \
             VALUES ('{}', '{ws_id}', '{}', 'illegal', now(), now())",
            new_id(),
            wiki.id
        ))
        .await;
    assert!(
        raw_insert.is_err(),
        "non-board trigger must reject wiki/diary"
    );
}

#[tokio::test]
async fn recurring_sweep_deterministic_clock_no_double_fire_and_bounded_limit() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sweep-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: ws_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Meetings".to_owned(),
        card_id_prefix: Some("MTG".to_owned()),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &user_id)
        .await
        .expect("board");

    // Sunday 2026-04-05 12:00 KST = 2026-04-05T03:00:00Z = 1_775_358_000_000
    let sunday_noon_kst = 1_775_358_000_000_i64;
    // Monday 2026-04-06 09:00 KST = 2026-04-06T00:00:00Z = 1_775_433_600_000
    let monday_9am_kst = 1_775_433_600_000_i64;
    // Next Monday 2026-04-13 09:00 KST = 1_776_038_400_000
    let next_monday_9am_kst = 1_776_038_400_000_i64;

    let tpl = test
        .create_board_card_template(
            &board.id,
            &NewBoardCardTemplate {
                name: "주간 회의록 틀".to_owned(),
                icon: "📝".to_owned(),
                title_pattern: "주간 회의록 {{date}} ({{week}})".to_owned(),
                default_properties: JsonMap::new(),
                body_markdown: "## 안건".to_owned(),
                is_default: false,
                recurrence: Some(TemplateRecurrence {
                    kind: TemplateRecurrenceKind::Weekly,
                    day: Some(1),
                    time: "09:00".to_owned(),
                    tz: "Asia/Seoul".to_owned(),
                }),
            },
            &user_id,
            sunday_noon_kst,
        )
        .await
        .expect("weekly template");
    assert_eq!(tpl.next_run_at, Some(monday_9am_kst));

    let housekeeping = test.system();
    // 1 ms before scheduled run: nothing fires.
    let before = housekeeping
        .sweep_due_card_templates(monday_9am_kst - 1, TEMPLATE_SWEEP_LIMIT, run_as_written)
        .await
        .expect("before sweep");
    assert_eq!(before.len(), 0);

    // Exactly at Monday 09:00 KST: fires once and advances next_run_at atomically.
    let first_fire = housekeeping
        .sweep_due_card_templates(monday_9am_kst, TEMPLATE_SWEEP_LIMIT, run_as_written)
        .await
        .expect("first fire");
    assert_eq!(first_fire.len(), 1);
    assert_eq!(
        first_fire[0].card.title,
        "주간 회의록 2026-04-06 (2026-W15)"
    );
    assert_eq!(first_fire[0].card.number, Some(1));
    assert!(first_fire[0].card.body.is_some());

    let after_tpl = test
        .get_board_card_template(&board.id, &tpl.id)
        .await
        .expect("reload")
        .expect("exists");
    assert_eq!(after_tpl.next_run_at, Some(next_monday_9am_kst));

    // Immediate retry at exact same timestamp or 10 seconds later must NOT double-fire.
    let retry_same = housekeeping
        .sweep_due_card_templates(monday_9am_kst, TEMPLATE_SWEEP_LIMIT, run_as_written)
        .await
        .expect("retry same");
    assert_eq!(retry_same.len(), 0);
    let retry_later = housekeeping
        .sweep_due_card_templates(
            monday_9am_kst + 10_000,
            TEMPLATE_SWEEP_LIMIT,
            run_as_written,
        )
        .await
        .expect("retry later");
    assert_eq!(retry_later.len(), 0);

    assert_bounded_sweep_limit(&test, &housekeeping, &ws_id, &user_id, monday_9am_kst).await;
    test.teardown().await;
}

async fn assert_bounded_sweep_limit(
    test: &Store,
    housekeeping: &Store,
    ws_id: &str,
    user_id: &str,
    base_ms: i64,
) {
    let mut extra_boards = Vec::new();
    for b in 0..3 {
        let mut extra = Container {
            id: new_id(),
            workspace_id: ws_id.to_owned(),
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Board,
            title: format!("Batch Board {b}"),
            ..Container::default()
        };
        test.insert_container_with_admin(&mut extra, user_id)
            .await
            .expect("extra board");
        extra_boards.push(extra.id);
    }
    for i in 0..55_usize {
        let target_board = &extra_boards[i / 20];
        test.create_board_card_template(
            target_board,
            &NewBoardCardTemplate {
                name: format!("Daily {i}"),
                recurrence: Some(TemplateRecurrence {
                    kind: TemplateRecurrenceKind::Daily,
                    day: None,
                    time: "08:00".to_owned(),
                    tz: "UTC".to_owned(),
                }),
                ..NewBoardCardTemplate::default()
            },
            user_id,
            base_ms,
        )
        .await
        .expect("daily template");
    }
    let next_day_due = base_ms + 2 * 24 * 60 * 60 * 1000;
    // The one organization takes half of each tick: 25, 25, the 5 left, then nothing.
    let half = TEMPLATE_SWEEP_LIMIT.div_ceil(2);
    for (tick, made) in [half, half, 5, 0].into_iter().enumerate() {
        let swept = housekeeping
            .sweep_due_card_templates(next_day_due, TEMPLATE_SWEEP_LIMIT, run_as_written)
            .await
            .expect("the tick sweeps");
        assert_eq!(swept.len(), made, "tick {tick}");
    }
}

/// One sweep takes the due runs round-robin by organization: one organization with more
/// runs due than a sweep takes does not hold up the single run of another, due later,
/// and takes half of a sweep at most when it is alone.
#[tokio::test]
async fn the_sweep_takes_due_runs_round_robin_by_organization() {
    let test = common::setup().await;
    let user_id = common::user(&test, "busy-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let busy = sweep_board(&test, &ws_id, &user_id, Vec::new()).await;
    let created = 1_775_433_600_000_i64;
    for name in ["Busy 1", "Busy 2", "Busy 3"] {
        daily_template(&test, &busy, &user_id, (name, "08:00"), created).await;
    }
    let (quiet_org, quiet_ws) = common::organization(&test, "Quiet").await;
    let quiet = test.for_org(&quiet_org).expect("the quiet organization");
    let quiet_user = common::user(&quiet, "quiet-owner").await;
    common::works_in(&quiet, &quiet_ws, &quiet_user).await;
    let board = sweep_board(&quiet, &quiet_ws, &quiet_user, Vec::new()).await;
    let late = daily_template(&quiet, &board, &quiet_user, ("Quiet", "08:01"), created)
        .await
        .next_run_at
        .expect("due");

    let swept = test
        .system()
        .sweep_due_card_templates(late, 2, run_as_written)
        .await
        .expect("swept");
    let orgs: BTreeSet<&str> = swept.iter().map(|card| card.org_id.as_str()).collect();
    assert_eq!(swept.len(), 2, "{swept:?}");
    assert_eq!(
        orgs,
        BTreeSet::from([test.org_id.as_str(), quiet_org.as_str()])
    );
    let alone = test
        .system()
        .sweep_due_card_templates(late, 2, run_as_written)
        .await
        .expect("swept again");
    assert_eq!(
        alone.len(),
        1,
        "two runs are due, of one organization: {alone:?}"
    );
    test.teardown().await;
}

/// A run that a deadlock rolls back stays due, and the next sweep makes its card: a
/// conflict that passes loses no run.
#[tokio::test]
async fn a_run_a_deadlock_rolls_back_stays_due() {
    let test = common::setup().await;
    let user_id = common::user(&test, "deadlock-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let first = sweep_board(&test, &ws_id, &user_id, Vec::new()).await;
    let second = sweep_board(&test, &ws_id, &user_id, Vec::new()).await;
    // The run holds the board its template's links name first, as it sorts first.
    let (paired, own) = if first < second {
        (first, second)
    } else {
        (second, first)
    };
    let link = CardPropertyDefinition {
        paired_board_id: Some(paired.clone()),
        ..CardPropertyDefinition::new(new_id(), "Linked", PropertyType::Relation)
    };
    let linking = ContainerPatch {
        updated_card_properties: vec![link],
        ..ContainerPatch::default()
    };
    let linked = test.patch_container_syncing_relations(&own, &linking, &user_id, None);
    linked.await.expect("linked");
    let template =
        daily_template(&test, &own, &user_id, ("Daily", "08:00"), 1_775_433_600_000).await;
    let due = template.next_run_at.expect("due");

    let mut admin = common::connect_past_the_store(&test.database_connection()).await;
    let held = format!("BEGIN; SELECT id FROM containers WHERE id = '{own}' FOR NO KEY UPDATE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(held))
        .execute(&mut admin)
        .await
        .expect("the template's board is held");
    let housekeeping = test.system();
    let sweep = tokio::spawn(async move {
        housekeeping
            .sweep_due_card_templates(due, TEMPLATE_SWEEP_LIMIT, run_as_written)
            .await
    });
    waits_for_a_lock(&test).await;
    // Asked for the board the run holds, the admin closes the circle. Each looks for a
    // deadlock once it has waited `deadlock_timeout` (a second): the run, which has
    // waited 200 ms longer, finds it first, and PostgreSQL ends its transaction.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let circle = format!("SELECT id FROM containers WHERE id = '{paired}' FOR NO KEY UPDATE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("{circle}; COMMIT")))
        .execute(&mut admin)
        .await
        .expect("the admin has the paired board once the run is rolled back, and is done");
    let swept = sweep.await.expect("the sweep ran").expect("swept");
    assert!(swept.is_empty(), "{swept:?}");
    let kept = test
        .get_board_card_template(&own, &template.id)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(kept.next_run_at, Some(due), "the run stays due");
    let again = test
        .system()
        .sweep_due_card_templates(due, TEMPLATE_SWEEP_LIMIT, run_as_written)
        .await
        .expect("swept again");
    assert_eq!(again.len(), 1, "the next sweep makes the card");
    test.teardown().await;
}

/// A board of the workspace with these card properties; its identifier.
async fn sweep_board(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    card_properties: Vec<CardPropertyDefinition>,
) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Sweep".to_owned(),
        card_properties,
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut board, user_id)
        .await
        .expect("board");
    board.id
}

/// A template of the board, `(name, time)`, made at `created`, that runs every day at
/// `time` UTC.
async fn daily_template(
    store: &Store,
    board_id: &str,
    user_id: &str,
    (name, time): (&str, &str),
    created: i64,
) -> fvoci_model::board_template::BoardCardTemplate {
    let input = NewBoardCardTemplate {
        name: name.to_owned(),
        recurrence: Some(TemplateRecurrence {
            kind: TemplateRecurrenceKind::Daily,
            day: None,
            time: time.to_owned(),
            tz: "UTC".to_owned(),
        }),
        ..NewBoardCardTemplate::default()
    };
    store
        .create_board_card_template(board_id, &input, user_id, created)
        .await
        .expect("daily template")
}

/// Waits until a transaction of the test's database waits for a lock.
async fn waits_for_a_lock(test: &common::TestStore) {
    for _ in 0..1000 {
        let waiting = test
            .texts_unchecked(
                "SELECT count(*)::text FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock'",
            )
            .await
            .expect("the activity");
        if waiting != ["0"] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("nothing waits for a lock");
}

#[tokio::test]
async fn atomic_unique_card_ids_concurrent_allocation() {
    let test = common::setup().await;
    let user_id = common::user(&test, "id-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: ws_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Engineering".to_owned(),
        card_id_prefix: Some("DEV".to_owned()),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &user_id)
        .await
        .expect("board");

    let mut handles = Vec::new();
    for idx in 0..12 {
        let store = test.store.clone();
        let board_id = board.id.clone();
        let uid = user_id.clone();
        handles.push(tokio::spawn(async move {
            let mut card = Block {
                id: new_id(),
                container_id: board_id,
                block_type: BlockType::Card,
                title: format!("Concurrent Card {idx}"),
                ..Block::default()
            };
            store
                .insert_block_renumbering(&mut card, &uid)
                .await
                .expect("concurrent insert succeeds");
            card.number.expect("allocated card number")
        }));
    }

    let mut numbers = BTreeSet::new();
    for handle in handles {
        let num = handle.await.expect("task joined");
        assert!(numbers.insert(num), "duplicate card number {num}");
    }
    let expected: BTreeSet<u32> = (1..=12).collect();
    assert_eq!(numbers, expected, "numbers must be gap-free 1..=12");
    assert_eq!(
        test.board_card_id_prefix(&board.id).await.expect("prefix"),
        Some("DEV".to_owned())
    );
    test.teardown().await;
}

#[tokio::test]
async fn two_way_relations_sync_and_deadlock_free_concurrent_writes() {
    let test = common::setup().await;
    let user_id = common::user(&test, "rel-owner").await;
    let ws_id = common::workspace_of(&test, &[&user_id]).await;
    let mut board_a = Container {
        id: new_id(),
        workspace_id: ws_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Projects".to_owned(),
        ..Container::default()
    };
    let mut board_b = Container {
        id: new_id(),
        workspace_id: ws_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Tasks".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board_a, &user_id)
        .await
        .expect("board a");
    test.insert_container_with_admin(&mut board_b, &user_id)
        .await
        .expect("board b");

    let prop_ab = new_id();
    let prop_ba = new_id();
    let mut paired_names = BTreeMap::new();
    paired_names.insert(prop_ab.clone(), "Linked Projects".to_owned());
    let (updated_a, reciprocals, _linked) = test
        .patch_container_syncing_relations(
            &board_a.id,
            &ContainerPatch {
                updated_card_properties: vec![CardPropertyDefinition {
                    id: prop_ab.clone(),
                    name: "Tasks".to_owned(),
                    property_type: PropertyType::Relation,
                    options: Vec::new(),
                    paired_board_id: Some(board_b.id.clone()),
                    paired_property_id: Some(prop_ba.clone()),
                    ..CardPropertyDefinition::default()
                }],
                paired_property_names: paired_names,
                ..ContainerPatch::default()
            },
            &user_id,
            None,
        )
        .await
        .expect("pair boards");
    assert_eq!(updated_a.card_properties.len(), 1);
    assert_eq!(reciprocals.len(), 1);
    assert_eq!(reciprocals[0].id, board_b.id);
    assert_eq!(reciprocals[0].card_properties.len(), 1);
    assert_eq!(reciprocals[0].card_properties[0].id, prop_ba);
    assert_eq!(reciprocals[0].card_properties[0].name, "Linked Projects");
    assert_eq!(
        reciprocals[0].card_properties[0].paired_board_id.as_deref(),
        Some(board_a.id.as_str())
    );
    assert_eq!(
        reciprocals[0].card_properties[0]
            .paired_property_id
            .as_deref(),
        Some(prop_ab.as_str())
    );

    // Create 8 cards on Board A and 8 cards on Board B.
    let (cards_a, cards_b) = seed_paired_cards(&test, &board_a.id, &board_b.id, &user_id).await;
    run_concurrent_bidirectional_writes(
        &test.store,
        &cards_a,
        &cards_b,
        &prop_ab,
        &prop_ba,
        &user_id,
    )
    .await;
    assert_symmetric_links(&test, &board_a.id, &board_b.id, &prop_ab, &prop_ba).await;
    assert_clear_and_disconnect(
        &test,
        &board_a.id,
        &board_b.id,
        &cards_a,
        &cards_b,
        &prop_ab,
        &prop_ba,
        &user_id,
    )
    .await;
    test.teardown().await;
}

async fn seed_paired_cards(
    test: &Store,
    source_board: &str,
    target_board: &str,
    user_id: &str,
) -> (Vec<String>, Vec<String>) {
    let mut cards_a = Vec::new();
    let mut cards_b = Vec::new();
    for i in 0..8 {
        let mut ca = Block {
            id: new_id(),
            container_id: source_board.to_owned(),
            block_type: BlockType::Card,
            title: format!("Project {i}"),
            ..Block::default()
        };
        test.insert_block_renumbering(&mut ca, user_id)
            .await
            .expect("card a");
        cards_a.push(ca.id);

        let mut cb = Block {
            id: new_id(),
            container_id: target_board.to_owned(),
            block_type: BlockType::Card,
            title: format!("Task {i}"),
            ..Block::default()
        };
        test.insert_block_renumbering(&mut cb, user_id)
            .await
            .expect("card b");
        cards_b.push(cb.id);
    }
    (cards_a, cards_b)
}

async fn run_concurrent_bidirectional_writes(
    store: &Store,
    cards_a: &[String],
    cards_b: &[String],
    prop_ab: &str,
    prop_ba: &str,
    user_id: &str,
) {
    let mut handles = Vec::new();
    for i in 0..8 {
        let store_ab = store.clone();
        let project_card_id = cards_a[i].clone();
        let task_card_id = cards_b[i].clone();
        let p_ab = prop_ab.to_owned();
        let uid = user_id.to_owned();
        handles.push(tokio::spawn(async move {
            let mut props = JsonMap::new();
            props.insert(
                p_ab,
                Value::Array(vec![RelationLink::new(&task_card_id).to_value().0]),
            );
            let patch = BlockPatch {
                property_changes: fvoci_model::PropertyChanges {
                    updated: props,
                    deleted: Vec::new(),
                },
                ..BlockPatch::default()
            };
            store_ab
                .patch_block_renumbering(&project_card_id, &patch, &uid, None)
                .await
                .expect("A->B write succeeds without deadlock");
        }));

        let store_ba = store.clone();
        let next_project_id = cards_a[(i + 1) % 8].clone();
        let task_id = cards_b[i].clone();
        let p_ba = prop_ba.to_owned();
        let uid = user_id.to_owned();
        handles.push(tokio::spawn(async move {
            let mut props = JsonMap::new();
            props.insert(
                p_ba,
                Value::Array(vec![RelationLink::new(&next_project_id).to_value().0]),
            );
            let patch = BlockPatch {
                property_changes: fvoci_model::PropertyChanges {
                    updated: props,
                    deleted: Vec::new(),
                },
                ..BlockPatch::default()
            };
            store_ba
                .patch_block_renumbering(&task_id, &patch, &uid, None)
                .await
                .expect("B->A write succeeds without deadlock");
        }));
    }
    for handle in handles {
        handle.await.expect("concurrent relation task joined");
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper verifies clear and disconnect"
)]
async fn assert_clear_and_disconnect(
    test: &Store,
    source_board: &str,
    target_board: &str,
    cards_a: &[String],
    cards_b: &[String],
    prop_ab: &str,
    prop_ba: &str,
    user_id: &str,
) {
    let clear_patch = BlockPatch {
        property_changes: fvoci_model::PropertyChanges {
            updated: JsonMap::from_iter([(prop_ba.to_owned(), Value::Array(Vec::new()))]),
            deleted: Vec::new(),
        },
        ..BlockPatch::default()
    };
    test.patch_block_renumbering(&cards_b[0], &clear_patch, user_id, None)
        .await
        .expect("clear on B");
    for project_card_id in cards_a {
        let ca = test.get_block(project_card_id).await.expect("reload a");
        let links: Vec<&str> = ca
            .fields
            .get(CARD_VALUES_FIELD)
            .and_then(|v| v.get(prop_ab))
            .and_then(Value::as_array)
            .map_or_default(|arr| arr.iter().filter_map(relation_link_card).collect());
        assert!(
            !links.contains(&cards_b[0].as_str()),
            "reciprocal link cleared on A"
        );
    }

    let (_updated_a, disconnected, _linked) = test
        .patch_container_syncing_relations(
            source_board,
            &ContainerPatch {
                updated_card_properties: vec![CardPropertyDefinition {
                    id: prop_ab.to_owned(),
                    name: "Tasks".to_owned(),
                    property_type: PropertyType::Relation,
                    options: Vec::new(),
                    paired_board_id: Some(target_board.to_owned()),
                    paired_property_id: None,
                    ..CardPropertyDefinition::default()
                }],
                ..ContainerPatch::default()
            },
            user_id,
            None,
        )
        .await
        .expect("disconnect pairing");
    assert_eq!(
        disconnected.len(),
        1,
        "reciprocal board updated on disconnect"
    );
    assert_eq!(
        disconnected[0].card_properties[0].paired_property_id, None,
        "reciprocal pairing cleared on target board"
    );
}

async fn assert_symmetric_links(
    test: &Store,
    source_board: &str,
    target_board: &str,
    prop_ab: &str,
    prop_ba: &str,
) {
    let all_a = test
        .get_blocks(&fvoci_store::BlockFilter::container(source_board).with_type(BlockType::Card))
        .await
        .expect("all a");
    let all_b: BTreeMap<String, Block> = test
        .get_blocks(&fvoci_store::BlockFilter::container(target_board).with_type(BlockType::Card))
        .await
        .expect("all b")
        .into_iter()
        .map(|b| (b.id.clone(), b))
        .collect();
    for ca in &all_a {
        let linked_b: Vec<&str> = ca
            .fields
            .get(CARD_VALUES_FIELD)
            .and_then(|v| v.get(prop_ab))
            .and_then(Value::as_array)
            .map_or_default(|arr| arr.iter().filter_map(relation_link_card).collect());
        for b_id in linked_b {
            let cb = &all_b[b_id];
            let back_links: Vec<&str> = cb
                .fields
                .get(CARD_VALUES_FIELD)
                .and_then(|v| v.get(prop_ba))
                .and_then(Value::as_array)
                .map_or_default(|arr| arr.iter().filter_map(relation_link_card).collect());
            assert!(
                back_links.contains(&ca.id.as_str()),
                "symmetric link missing: {} -> {} but {} has {:?}",
                ca.id,
                b_id,
                b_id,
                back_links
            );
        }
    }
}
