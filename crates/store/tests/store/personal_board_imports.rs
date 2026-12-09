//! A calendar appended onto a board: the due date and done rules a repeating event needs
//! are set by an append that stores one, and by none whose repeating events the board
//! already has.

use fvoci_model::{
    Block, BlockType, CardPropertyDefinition, Container, ContainerVisibility, DoneWhen, JsonMap,
    PropertyColor, PropertyOption, PropertyType, RECURRENCE_FIELD, Recurrence, RecurrenceAnchor,
    RecurrenceMode, RecurrenceUnit, new_id,
};
use fvoci_store::personal_imports::{
    ICS_UID_FIELD, PersonalBoardAppend, PersonalBoardAppended, PersonalBoardPlan,
};
use serde_json::{Value, json};

use crate::common;

fn properties() -> Vec<CardPropertyDefinition> {
    let mut status = CardPropertyDefinition::new("status", "Status", PropertyType::Select);
    status.options = vec![PropertyOption::new("done", "Done", PropertyColor::Green)];
    vec![
        status,
        CardPropertyDefinition::new("due", "Due", PropertyType::Date),
    ]
}

/// The card of the event `uid`.
fn event(board_id: &str, uid: &str) -> Block {
    let mut fields = JsonMap::new();
    fields.insert("properties".to_owned(), json!({}));
    fields.insert("contentOrder".to_owned(), json!([]));
    fields.insert(ICS_UID_FIELD.to_owned(), Value::from(uid));
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: uid.to_owned(),
        fields,
        ..Block::default()
    }
}

/// The card of the event `uid`, repeating weekly.
fn weekly(board_id: &str, uid: &str) -> Block {
    let rule = Recurrence {
        every: 1,
        unit: RecurrenceUnit::Week,
        anchor: RecurrenceAnchor::Due,
        from: None,
        by_weekday: Vec::new(),
        until: None,
        mode: RecurrenceMode::SpawnNext,
    };
    let mut card = event(board_id, uid);
    card.fields.insert(
        RECURRENCE_FIELD.to_owned(),
        serde_json::to_value(rule).expect("a rule"),
    );
    card
}

/// A plan of `blocks` against `board` as it is, setting the rules a repeating card needs.
fn plan(board: &Container, blocks: Vec<Block>) -> PersonalBoardPlan {
    PersonalBoardPlan {
        expected_properties: board.card_properties.clone(),
        expected_due_date_property_id: board.due_date_property_id.clone(),
        expected_done_when: board.done_when.clone(),
        updated_properties: board.card_properties.clone(),
        updated_due_date_property_id: Some("due".to_owned()),
        updated_done_when: Some(DoneWhen {
            property_id: "status".to_owned(),
            option_ids: vec!["done".to_owned()],
        }),
        blocks,
    }
}

fn stored(answer: PersonalBoardAppend) -> PersonalBoardAppended {
    match answer {
        PersonalBoardAppend::Stored(appended) => *appended,
        PersonalBoardAppend::Changed(board) => panic!("the board changed: {board:?}"),
    }
}

#[tokio::test]
async fn a_board_gets_the_rules_of_a_repeating_event_only_where_one_is_stored() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id,
        visibility: ContainerVisibility::Private,
        title: "calendar".to_owned(),
        card_properties: properties(),
        ..Container::default()
    };
    test.insert_container(&mut board, &user_id)
        .await
        .expect("the board is stored");
    let mut first = plan(&board, vec![event(&board.id, "standup")]);
    first.updated_due_date_property_id = None;
    first.updated_done_when = None;
    let answer = test.append_personal_board_import(&board.id, first, &user_id);
    let board = stored(answer.await.expect("the append answers")).board;

    // The standup again, repeating now, is a duplicate: a lunch once is all that is new.
    let again = vec![weekly(&board.id, "standup"), event(&board.id, "lunch")];
    let answer = test.append_personal_board_import(&board.id, plan(&board, again), &user_id);
    let appended = stored(answer.await.expect("the append answers"));
    assert_eq!(appended.skipped_duplicates.len(), 1);
    assert_eq!(appended.blocks.len(), 1, "the lunch");
    let rules = (
        &appended.board.due_date_property_id,
        &appended.board.done_when,
    );
    assert_eq!(rules, (&None, &None), "no repeating card was stored");
    assert!(!appended.board_changed);

    let weekly = vec![weekly(&board.id, "retro")];
    let answer = test.append_personal_board_import(&board.id, plan(&board, weekly), &user_id);
    let appended = stored(answer.await.expect("the append answers"));
    assert!(
        appended.board_changed,
        "a repeating card is stored with its rules"
    );
    assert_eq!(appended.board.due_date_property_id.as_deref(), Some("due"));
}
