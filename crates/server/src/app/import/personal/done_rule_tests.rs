//! A task is done on the board exactly when it is done in its export: whatever property
//! the board's done rule reads (a select, a multi-select or a checkbox), and whatever the
//! columns of the export are called.

use std::fmt::Write as _;

use fvoci_model::{
    Block, BlockType, CARD_VALUES_FIELD, CardPropertyDefinition, Container, DoneWhen, JsonMap,
    PropertyColor, PropertyOption, PropertyType, is_card_done,
};
use fvoci_store::personal_imports::PersonalBoardPlan;

use super::BoardDraft;
use super::board_append::{SchemaAccess, plan_for_existing_board};
use super::board_plan::draft_to_staged_archive;
use super::tasks::convert_tasks_bytes;
use crate::app::import::summary::{BundleLimits, ImportFormat};

/// A `TickTick` backup of these `(title, status, column)` tasks: status `1` is done.
fn ticktick(tasks: &[(&str, &str, &str)]) -> BoardDraft {
    let mut csv = String::from(concat!(
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",",
        "\"Is All Day\",\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",",
        "\"Status\",\"Created Time\",\"Completed Time\",\"Order\",\"Timezone\",",
        "\"Is Floating\",\"Column Name\",\"View Mode\",\"taskId\",\"parentId\"\n",
    ));
    for (idx, (title, status, column)) in tasks.iter().enumerate() {
        writeln!(
            csv,
            "\"Work\",\"Sprint\",\"{title}\",\"TEXT\",\"\",\"\",\"false\",\"\",\"\",\"\",\
             \"\",\"0\",\"{status}\",\"\",\"\",\"0\",\"\",\"false\",\"{column}\",\"kanban\",\
             \"t{idx}\",\"\""
        )
        .expect("write to a string");
    }
    convert_tasks_bytes(
        csv.as_bytes(),
        "ticktick.csv",
        ImportFormat::Ticktick,
        &BundleLimits::default(),
    )
    .expect("TickTick CSV")
}

fn select(
    id: &str,
    name: &str,
    kind: PropertyType,
    labels: &[(&str, &str)],
) -> CardPropertyDefinition {
    let mut def = CardPropertyDefinition::new(id, name, kind);
    def.options = labels
        .iter()
        .map(|(id, label)| PropertyOption::new(*id, *label, PropertyColor::Gray))
        .collect();
    def
}

fn board(properties: Vec<CardPropertyDefinition>, rule: (&str, &[&str])) -> Container {
    Container {
        id: "board".to_owned(),
        card_properties: properties,
        done_when: Some(DoneWhen {
            property_id: rule.0.to_owned(),
            option_ids: rule.1.iter().map(|id| (*id).to_owned()).collect(),
        }),
        ..Container::default()
    }
}

fn values(block: &Block) -> JsonMap {
    block
        .fields
        .get(CARD_VALUES_FIELD)
        .and_then(|values| values.as_object())
        .cloned()
        .unwrap_or_default()
}

/// Whether the card titled `title` is done by the board's rule after the append.
fn done_after(plan: &PersonalBoardPlan, title: &str) -> bool {
    let card = plan
        .blocks
        .iter()
        .find(|block| block.block_type == BlockType::Card && block.title == title)
        .expect("the card");
    is_card_done(
        &values(card),
        &plan.updated_properties,
        plan.updated_done_when.as_ref(),
    )
}

#[test]
fn a_task_appended_is_done_on_the_board_by_a_checkbox_or_multi_select_rule_as_in_its_export() {
    let status = || {
        select(
            "status",
            "Status",
            PropertyType::Select,
            &[("todo", "To do")],
        )
    };
    let checkbox = board(
        vec![
            status(),
            CardPropertyDefinition::new("finished", "Finished", PropertyType::Checkbox),
        ],
        ("finished", &[]),
    );
    let labels = select(
        "labels",
        "Labels",
        PropertyType::MultiSelect,
        &[("urgent", "Urgent"), ("closed", "Closed")],
    );
    let multi = board(vec![status(), labels], ("labels", &["closed"]));
    let draft = ticktick(&[("Shipped", "1", ""), ("Writing", "0", "")]);
    for board in [&checkbox, &multi] {
        for access in [SchemaAccess::Extend, SchemaAccess::ReadOnly] {
            let (plan, _) = plan_for_existing_board(&draft, board, access).expect("a plan");
            let rule = &board.card_properties[1].name;
            assert!(done_after(&plan, "Shipped"), "done by {rule}, {access:?}");
            assert!(!done_after(&plan, "Writing"), "open by {rule}, {access:?}");
        }
    }
}

#[test]
fn a_task_open_in_its_export_is_open_on_the_board_whatever_its_column_is_called() {
    // The board is done at "Shipped"; an open TickTick task sits in a column of that name.
    let status = select(
        "status",
        "Status",
        PropertyType::Select,
        &[("todo", "To do"), ("shipped", "Shipped")],
    );
    let target = board(vec![status], ("status", &["shipped"]));
    let draft = ticktick(&[("Waiting for review", "0", "Shipped"), ("Out", "1", "")]);
    for access in [SchemaAccess::Extend, SchemaAccess::ReadOnly] {
        let (plan, warnings) = plan_for_existing_board(&draft, &target, access).expect("a plan");
        assert!(!done_after(&plan, "Waiting for review"), "{access:?}");
        assert!(done_after(&plan, "Out"), "{access:?}");
        assert!(
            warnings
                .iter()
                .any(|w| w.reason.contains("marks a card done")),
            "{warnings:?}"
        );
    }

    // A new board from To Do lists, one of them called "Done" and holding an open task.
    let json = r#"{"lists": [{"displayName": "Errands", "tasks": [
        {"id": "a", "title": "Buy milk", "status": "notStarted"}
    ]}, {"displayName": "Done", "tasks": [
        {"id": "b", "title": "Still open", "status": "notStarted"},
        {"id": "c", "title": "Paid rent", "status": "completed"}
    ]}]}"#;
    let draft = convert_tasks_bytes(
        json.as_bytes(),
        "todo.json",
        ImportFormat::MsTodo,
        &BundleLimits::default(),
    )
    .expect("To Do JSON");
    let staged = draft_to_staged_archive(draft).expect("a board");
    let made = &staged.containers[0];
    let done = |title: &str| {
        let card = made
            .blocks
            .iter()
            .find(|block| block.title == title)
            .expect("the card");
        let rule = made.container.done_when.as_ref();
        is_card_done(&values(card), &made.container.card_properties, rule)
    };
    assert!(!done("Still open"), "open in a list called Done");
    assert!(!done("Buy milk"));
    assert!(done("Paid rent"));
}
