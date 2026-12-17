//! Store tests for trips: the notes a trip starts with and where a new note goes, what
//! else a trip refuses to hold, the snapshot that reads a trip and its plan, a change of
//! the home currency and the budget, and a workbook written over a trip.

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BlockError, BlockType, Body, Container, ContainerKind, ContainerMember, ContainerRole,
    ContainerVisibility, JsonMap, NewTripExpense, NewTripNote, NewTripTraveler, TripNote,
    TripNoteSeed, TripSectionKind, TripSeedLanguage, TripSettings, TripSettingsUpdate,
    TripTraveler, WorkspaceRole, new_id, note_field_map, seed_trip_notes,
};
use fvoci_store::{ExternalGeoDefault, Standing, Store, StoreError, TripImportBundle};
use serde_json::json;

use crate::boards::new_board;
use crate::common;

const DAY: TripSectionKind = TripSectionKind::Day;

async fn a_trip(store: &Store, workspace_id: &str, user_id: &str) -> Container {
    let mut trip = Container {
        kind: ContainerKind::Trip,
        title: "Trip".to_owned(),
        ..new_board(&new_id(), workspace_id, ContainerVisibility::Private)
    };
    store
        .insert_container_with_admin(&mut trip, user_id)
        .await
        .expect("trip stored");
    trip
}

/// The section and day of each note, in their order.
fn sections(notes: &[TripNote]) -> Vec<(TripSectionKind, Option<&str>)> {
    notes
        .iter()
        .map(|note| (note.section_kind, note.day_date.as_deref()))
        .collect()
}

fn ids(notes: &[TripNote]) -> Vec<&str> {
    notes.iter().map(|note| note.id.as_str()).collect()
}

fn block_error<T: std::fmt::Debug>(result: Result<T, StoreError>) -> BlockError {
    match result {
        Err(StoreError::InvalidBlock { source, .. }) => source,
        other => panic!("expected StoreError::InvalidBlock, got {other:?}"),
    }
}

fn said(text: &str) -> Body {
    Body::from_stored(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}]}))
}

#[tokio::test]
async fn a_trip_starts_with_its_notes_once_and_is_read_in_one_statement_by_its_indexes() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let trip = a_trip(&test, &workspace_id, &user_id).await;
    let (start, end) = (Some("2026-07-10"), Some("2026-07-12"));
    let seeds = seed_trip_notes(start, end, TripSeedLanguage::English);
    let blocked = ExternalGeoDefault::Blocked;
    let (settings, notes) = test
        .init_trip(&trip.id, blocked, (start, end), &seeds, &user_id)
        .await
        .expect("trip begun");
    assert_eq!(settings.start_date.as_deref(), start);
    assert_eq!(
        notes.len(),
        5,
        "an overview, a note for each day and the Plan B"
    );
    let (_, again) = test
        .init_trip(&trip.id, blocked, (start, end), &seeds, &user_id)
        .await
        .expect("trip begun again");
    assert!(again.is_empty(), "a trip with notes gets no more");

    let alice = NewTripTraveler {
        name: "Alice".to_owned(),
        ..NewTripTraveler::default()
    };
    let alice = test
        .create_trip_traveler(&trip.id, &alice)
        .await
        .expect("traveler");
    let lunch = NewTripExpense {
        expense_date: "2026-07-10".to_owned(),
        title: "Lunch".to_owned(),
        amount_minor: 2500,
        currency: "USD".to_owned(),
        paid_by_traveler_id: Some(alice.id.clone()),
        ..NewTripExpense::default()
    };
    test.create_trip_expense(&trip.id, &lunch)
        .await
        .expect("expense");

    let read = test.read_trip(&trip.id).await.expect("trip read");
    assert_eq!(
        sections(&read.notes),
        [
            (TripSectionKind::Overview, None),
            (DAY, Some("2026-07-10")),
            (DAY, Some("2026-07-11")),
            (DAY, Some("2026-07-12")),
            (TripSectionKind::PlanB, None),
        ]
    );
    assert_eq!(read.settings.end_date.as_deref(), end);
    assert_eq!(read.travelers, [alice]);
    assert_eq!(read.expenses.len(), 1);
    assert_eq!(read.expenses[0].title, "Lunch");

    let plan = test
        .plan_of_the_trip_read(&trip.id)
        .await
        .expect("explained")
        .join("\n");
    assert!(!plan.contains("Seq Scan"), "no table read whole:\n{plan}");
    assert!(
        matches!(
            test.read_trip(&new_id()).await,
            Err(StoreError::NotFound(_))
        ),
        "no trip of that identifier"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_note_goes_where_it_is_put_and_a_trip_holds_nothing_but_notes() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let trip = a_trip(&test, &workspace_id, &user_id).await;
    let seeds = seed_trip_notes(None, None, TripSeedLanguage::Korean);
    let (_, notes) = test
        .init_trip(
            &trip.id,
            ExternalGeoDefault::Blocked,
            (None, None),
            &seeds,
            &user_id,
        )
        .await
        .expect("trip begun");
    let [overview, day, plan_b] = [&notes[0].id, &notes[1].id, &notes[2].id];

    let second = NewTripNote {
        title: "Day 2".to_owned(),
        section_kind: Some(DAY),
        day_date: Some("2026-07-11".to_owned()),
        after: Some(day.clone()),
    };
    let made = test
        .create_trip_note(&trip.id, &second, None, &user_id)
        .await
        .expect("note added")
        .first;
    let read = test.read_trip(&trip.id).await.expect("trip read");
    assert_eq!(ids(&read.notes), [overview, day, &made.id, plan_b]);
    let moved = test
        .move_trip_note(&trip.id, plan_b, "", &user_id)
        .await
        .expect("note moved");
    assert_eq!(&moved.first.id, plan_b);
    let read = test.read_trip(&trip.id).await.expect("trip read");
    assert_eq!(ids(&read.notes), [plan_b, overview, day, &made.id]);

    let on_trip = |block_type, parent: &str, fields| Block {
        id: new_id(),
        container_id: trip.id.clone(),
        parent_id: parent.to_owned(),
        block_type,
        title: "x".to_owned(),
        fields,
        ..Block::default()
    };
    let mut card = on_trip(BlockType::Card, "", JsonMap::default());
    let refused = block_error(test.insert_block(&mut card, &user_id).await);
    assert_eq!(refused, BlockError::NotNoteOnTrip);
    let mut below = on_trip(BlockType::Page, day, note_field_map(DAY, None));
    let refused = block_error(test.insert_block(&mut below, &user_id).await);
    assert_eq!(refused, BlockError::NoteBelowBlock);
    let mut fields = note_field_map(TripSectionKind::Overview, None);
    fields.insert("dayDate".to_owned(), json!("2026-07-10"));
    let mut dated = on_trip(BlockType::Page, "", fields);
    let refused = block_error(test.insert_block(&mut dated, &user_id).await);
    assert!(
        matches!(
            refused,
            BlockError::InvalidNoteField {
                field: "dayDate",
                ..
            }
        ),
        "{refused:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_workbook_written_over_a_trip_keeps_each_matching_note_in_the_workbooks_order() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let trip = a_trip(&test, &workspace_id, &user_id).await;
    let (start, end) = (Some("2026-07-10"), Some("2026-07-11"));
    let seeds = seed_trip_notes(start, end, TripSeedLanguage::English);
    let allowed = ExternalGeoDefault::Allowed;
    let (settings, _) = test
        .init_trip(&trip.id, allowed, (start, end), &seeds, &user_id)
        .await
        .expect("trip begun");
    let old = NewTripTraveler {
        name: "Old".to_owned(),
        ..NewTripTraveler::default()
    };
    test.create_trip_traveler(&trip.id, &old)
        .await
        .expect("traveler");
    let before = test.read_trip(&trip.id).await.expect("trip read").notes;
    let [overview, day_10, day_11, plan_b] = [0, 1, 2, 3].map(|at| before[at].id.as_str());

    let seed = |section, day: Option<&str>, text: &str| TripNoteSeed {
        title: text.to_owned(),
        section_kind: section,
        day_date: day.map(str::to_owned),
        body: Some(said(text)),
    };
    let bundle = TripImportBundle {
        title: "Ignored".to_owned(),
        settings: TripSettings::default(),
        settings_update: TripSettingsUpdate {
            start_date: Some(Some("2026-07-10".to_owned())),
            end_date: Some(Some("2026-07-12".to_owned())),
            ..TripSettingsUpdate::default()
        },
        travelers: vec![TripTraveler {
            id: "alice".to_owned(),
            name: "Alice".to_owned(),
            ..TripTraveler::default()
        }],
        notes: vec![
            seed(TripSectionKind::Overview, None, "new overview"),
            seed(DAY, Some("2026-07-10"), "canyon"),
            seed(DAY, Some("2026-07-12"), "added day"),
            seed(TripSectionKind::PlanB, None, "rain"),
        ],
        expenses: Vec::new(),
    };
    let held: Vec<String> = before.iter().map(|note| note.id.clone()).collect();
    let admin = test
        .get_member_for_container(&trip.id, &user_id)
        .await
        .expect("the trip's admin");
    let asked = Standing {
        user_id: &user_id,
        workspace_role: Some(WorkspaceRole::Member),
        member: Some(&admin),
        team_role: None,
    };
    let refused = test
        .replace_trip_from_bundle(&trip.id, &bundle, &held[1..], asked)
        .await;
    assert!(
        matches!(&refused, Err(StoreError::Stale { id, .. }) if id == overview),
        "a note the caller does not hold the room of is not written over: {refused:?}"
    );
    let (updated, written, trashed) = test
        .replace_trip_from_bundle(&trip.id, &bundle, &held, asked)
        .await
        .expect("workbook written over the trip");
    assert_eq!(updated.title, "Trip", "a named trip keeps its title");
    assert_eq!(written.len(), 4);
    let trashed: Vec<&str> = trashed.iter().map(|note| note.id.as_str()).collect();
    assert_eq!(trashed, [day_11], "the day the workbook has none for");

    let read = test.read_trip(&trip.id).await.expect("trip read");
    let after = ids(&read.notes);
    assert_eq!(
        [after[0], after[1], after[3]],
        [overview, day_10, plan_b],
        "each note of the workbook over the trip's of its section and day"
    );
    assert_eq!(
        sections(&read.notes)[2],
        (DAY, Some("2026-07-12")),
        "the added day where the workbook has it, before the Plan B"
    );
    let titles: Vec<&str> = read.notes.iter().map(|note| note.title.as_str()).collect();
    assert_eq!(titles, ["new overview", "canyon", "added day", "rain"]);
    let overview_body = serde_json::to_string(&read.notes[0].body).expect("body");
    assert!(overview_body.contains("new overview"), "{overview_body}");
    let names: Vec<&str> = read.travelers.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Alice"], "travelers anew");
    assert_eq!(read.settings.end_date.as_deref(), Some("2026-07-12"));
    assert_eq!(
        read.settings.allow_external_geo, settings.allow_external_geo,
        "the trip keeps its own map setting"
    );
    assert!(read.settings.allow_external_geo);
    test.teardown().await;
}

/// A trip of the starter notes of three days, each body `bytes` long, and its notes.
async fn a_trip_of_long_notes(
    test: &Store,
    workspace_id: &str,
    user_id: &str,
    bytes: usize,
) -> (Container, Vec<TripNote>) {
    let trip = a_trip(test, workspace_id, user_id).await;
    let (start, end) = (Some("2026-07-10"), Some("2026-07-12"));
    let seeds: Vec<TripNoteSeed> = seed_trip_notes(start, end, TripSeedLanguage::English)
        .into_iter()
        .enumerate()
        .map(|(at, seed)| TripNoteSeed {
            body: Some(said(&format!("{at}{}", "x".repeat(bytes)))),
            ..seed
        })
        .collect();
    let geo = ExternalGeoDefault::Blocked;
    test.init_trip(&trip.id, geo, (start, end), &seeds, user_id)
        .await
        .expect("trip begun");
    let notes = test.read_trip(&trip.id).await.expect("trip read").notes;
    (trip, notes)
}

/// The text of a note's body as [`said`] writes it.
fn text_of(note: &TripNote) -> String {
    let body = serde_json::to_value(&note.body).expect("a body");
    body["content"][0]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn a_trip_is_read_in_one_snapshot_with_each_note_a_row_of_its_own() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    // Notes are no longer one aggregate: their bodies are read as they are, whole.
    let long = 512 * 1024;
    let (trip, notes) = a_trip_of_long_notes(&test, &workspace_id, &user_id, long).await;
    assert_eq!(
        sections(&notes),
        [
            (TripSectionKind::Overview, None),
            (DAY, Some("2026-07-10")),
            (DAY, Some("2026-07-11")),
            (DAY, Some("2026-07-12")),
            (TripSectionKind::PlanB, None),
        ],
        "the notes in their order"
    );
    for (at, note) in notes.iter().enumerate() {
        assert_eq!(text_of(note), format!("{at}{}", "x".repeat(long)), "{at}");
    }
    let again = test.read_trip(&trip.id).await.expect("trip read again");
    assert_eq!(ids(&again.notes), ids(&notes), "the same order every read");
    let plan = test
        .plan_of_the_trip_read(&trip.id)
        .await
        .expect("explained")
        .join("\n");
    assert!(!plan.contains("Seq Scan"), "no table read whole:\n{plan}");
    assert_eq!(
        plan.matches("Planning Time").count(),
        2,
        "two statements:\n{plan}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_new_home_currency_says_the_budget_in_it_or_none() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let trip = a_trip(&test, &workspace_id, &user_id).await;
    let put = async |update: TripSettingsUpdate| test.put_trip_settings(&trip.id, &update).await;
    let home = |code: &str| Some(code.to_owned());
    let set = put(TripSettingsUpdate {
        home_currency: home("KRW"),
        budget_home_minor: Some(Some(100_000)),
        ..TripSettingsUpdate::default()
    })
    .await
    .expect("a budget in won");
    assert_eq!(set.budget_home_minor, Some(100_000));

    let refused = put(TripSettingsUpdate {
        home_currency: home("usd"),
        ..TripSettingsUpdate::default()
    })
    .await;
    let Err(StoreError::Refused(refused)) = refused else {
        panic!("100000 won are not 1000.00 dollars: {refused:?}");
    };
    let pointers: Vec<&str> = refused.iter().map(|r| r.pointer.as_str()).collect();
    assert_eq!(pointers, ["/budgetHomeMinor"]);
    let kept = test.get_trip_settings(&trip.id).await.expect("settings");
    assert_eq!(
        (kept.home_currency.as_str(), kept.budget_home_minor),
        ("KRW", Some(100_000)),
        "nothing written"
    );

    let same = put(TripSettingsUpdate {
        home_currency: home(" krw "),
        default_trip_currency: home("JPY"),
        ..TripSettingsUpdate::default()
    })
    .await
    .expect("the same home currency keeps the budget");
    assert_eq!(same.budget_home_minor, Some(100_000));
    let dollars = put(TripSettingsUpdate {
        home_currency: home("USD"),
        budget_home_minor: Some(Some(75_000)),
        ..TripSettingsUpdate::default()
    })
    .await
    .expect("a budget in dollars");
    assert_eq!(
        (dollars.home_currency.as_str(), dollars.budget_home_minor),
        ("USD", Some(75_000))
    );
    let cleared = put(TripSettingsUpdate {
        home_currency: home("EUR"),
        budget_home_minor: Some(None),
        ..TripSettingsUpdate::default()
    })
    .await
    .expect("no budget");
    assert_eq!(cleared.budget_home_minor, None);
    let free = put(TripSettingsUpdate {
        home_currency: home("GBP"),
        ..TripSettingsUpdate::default()
    })
    .await
    .expect("a trip without a budget changes its home currency alone");
    assert_eq!(free.home_currency, "GBP");
    test.teardown().await;
}

/// A workbook of an overview and the day `2026-07-10`, saying `settings_update` of the
/// trip's settings.
fn a_workbook_of_two_notes(settings_update: TripSettingsUpdate) -> TripImportBundle {
    let seed = |section, day: Option<&str>| TripNoteSeed {
        title: "from the workbook".to_owned(),
        section_kind: section,
        day_date: day.map(str::to_owned),
        body: Some(said("from the workbook")),
    };
    TripImportBundle {
        title: "Ignored".to_owned(),
        settings: TripSettings::default(),
        settings_update,
        travelers: Vec::new(),
        notes: vec![
            seed(TripSectionKind::Overview, None),
            seed(DAY, Some("2026-07-10")),
        ],
        expenses: Vec::new(),
    }
}

#[tokio::test]
async fn a_workbook_is_written_only_by_its_writer_as_checked_over_the_settings_under_the_lock() {
    let test = common::setup().await;
    let owner = common::user(&test, "owner").await;
    let editor = common::user(&test, "editor").await;
    let workspace_id = common::workspace_of(&test, &[&owner, &editor]).await;
    let (trip, before) = a_trip_of_long_notes(&test, &workspace_id, &owner, 8).await;
    let as_editor = ContainerMember::new(&trip.id, &editor, ContainerRole::Editor);
    test.save_member(&as_editor).await.expect("an editor");
    // What the check of the request found, before the workbook was read.
    let asked = Standing {
        user_id: &editor,
        workspace_role: Some(WorkspaceRole::Member),
        member: Some(&as_editor),
        team_role: None,
    };
    let mut bundle = a_workbook_of_two_notes(TripSettingsUpdate {
        home_currency: Some("KRW".to_owned()),
        ..TripSettingsUpdate::default()
    });
    let held: Vec<String> = before.iter().map(|note| note.id.clone()).collect();

    // Demoted, then removed, while the workbook was read: nothing is written.
    let as_viewer = ContainerMember::new(&trip.id, &editor, ContainerRole::Viewer);
    test.save_member(&as_viewer).await.expect("demoted");
    let demoted = test
        .replace_trip_from_bundle(&trip.id, &bundle, &held, asked)
        .await;
    assert!(
        matches!(demoted, Err(StoreError::NotFound(_))),
        "{demoted:?}"
    );
    test.delete_member(&trip.id, &editor)
        .await
        .expect("removed");
    let removed = test
        .replace_trip_from_bundle(&trip.id, &bundle, &held, asked)
        .await;
    assert!(
        matches!(removed, Err(StoreError::NotFound(_))),
        "{removed:?}"
    );
    let read = test.read_trip(&trip.id).await.expect("trip read");
    assert_eq!(ids(&read.notes), ids(&before), "no note written or trashed");
    assert_eq!(text_of(&read.notes[0]), text_of(&before[0]));

    // Settings changed after the trip was read for the workbook: what the workbook
    // leaves out stays as the trip has it under the lock.
    test.save_member(&as_editor).await.expect("an editor again");
    let rates = BTreeMap::from([("JPY".to_owned(), 9.1)]);
    test.put_trip_settings(
        &trip.id,
        &TripSettingsUpdate {
            default_trip_currency: Some("JPY".to_owned()),
            exchange_rates: Some(rates.clone()),
            budget_home_minor: Some(Some(500_000)),
            share_hide_expenses: Some(true),
            ..TripSettingsUpdate::default()
        },
    )
    .await
    .expect("settings changed meanwhile");
    let (_, written, _) = test
        .replace_trip_from_bundle(&trip.id, &bundle, &held, asked)
        .await
        .expect("written by the editor the check let in");
    assert_eq!(written.len(), 2);
    let settings = test.read_trip(&trip.id).await.expect("trip read").settings;
    assert_eq!(settings.default_trip_currency, "JPY");
    assert_eq!(settings.exchange_rates, rates);
    assert_eq!(settings.budget_home_minor, Some(500_000));
    assert!(settings.share_hide_expenses, "its privacy stays its own");
    assert_eq!(
        (settings.start_date.as_deref(), settings.end_date.as_deref()),
        (Some("2026-07-10"), Some("2026-07-12")),
        "dates the workbook leaves out stay"
    );

    // A workbook that clears the budget and changes the home currency clears it.
    bundle.settings_update = TripSettingsUpdate {
        home_currency: Some("USD".to_owned()),
        budget_home_minor: Some(None),
        end_date: Some(None),
        ..TripSettingsUpdate::default()
    };
    let held: Vec<String> = written.iter().map(|note| note.id.clone()).collect();
    test.replace_trip_from_bundle(&trip.id, &bundle, &held, asked)
        .await
        .expect("written again");
    let settings = test.read_trip(&trip.id).await.expect("trip read").settings;
    assert_eq!(
        (settings.home_currency.as_str(), settings.budget_home_minor),
        ("USD", None)
    );
    assert_eq!(settings.end_date, None, "cleared as the workbook says");
    assert_eq!(settings.default_trip_currency, "JPY");
    test.teardown().await;
}

#[tokio::test]
async fn an_untitled_trip_adopts_the_workbooks_title_while_a_named_trip_keeps_its_own() {
    let test = common::setup().await;
    let user_id = common::user(&test, "traveler").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;

    let mut untitled = Container {
        kind: ContainerKind::Trip,
        title: String::new(),
        ..new_board(&new_id(), &workspace_id, ContainerVisibility::Private)
    };
    let admin = test
        .insert_container_with_admin(&mut untitled, &user_id)
        .await
        .expect("untitled trip stored");
    let seeds = seed_trip_notes(None, None, TripSeedLanguage::English);
    let (_, notes) = test
        .init_trip(
            &untitled.id,
            ExternalGeoDefault::Blocked,
            (None, None),
            &seeds,
            &user_id,
        )
        .await
        .expect("untitled trip begun");
    let held: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
    let asked = Standing {
        user_id: &user_id,
        workspace_role: Some(WorkspaceRole::Member),
        member: Some(&admin),
        team_role: None,
    };

    let mut bundle = a_workbook_of_two_notes(TripSettingsUpdate::default());
    bundle.title = "  Jeju Spring  ".to_owned();
    let (adopted, written, _) = test
        .replace_trip_from_bundle(&untitled.id, &bundle, &held, asked)
        .await
        .expect("untitled trip replaced");
    assert_eq!(adopted.title, "Jeju Spring");
    let stored = test
        .get_container(&untitled.id)
        .await
        .expect("stored untitled trip");
    assert_eq!(stored.title, "Jeju Spring");

    bundle.title = "Renamed By Second Workbook".to_owned();
    let held_after: Vec<String> = written.iter().map(|note| note.id.clone()).collect();
    let (kept, _, _) = test
        .replace_trip_from_bundle(&untitled.id, &bundle, &held_after, asked)
        .await
        .expect("named trip replaced");
    assert_eq!(kept.title, "Jeju Spring");
    let stored_again = test
        .get_container(&untitled.id)
        .await
        .expect("stored named trip");
    assert_eq!(stored_again.title, "Jeju Spring");
    test.teardown().await;
}
