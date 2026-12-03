//! A spreadsheet's cards added to a board as planned: the write checks the board's
//! properties are those the plan was made against, and stores nothing where they are
//! not, or where the plan makes no cards.

use fvoci_model::{
    CardPropertyDefinition, Container, ContainerVisibility, ImportColumn, ImportRow, NewOptions,
    PropertyType, SpreadsheetCards, new_id, plan_cards,
};
use fvoci_store::{BlockFilter, Previews, Store};

use crate::common;

fn property(id: &str, name: &str) -> CardPropertyDefinition {
    CardPropertyDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        property_type: PropertyType::Text,
        options: Vec::new(),
    }
}

/// Rows titled `titles`, each with a value of a new text property `Note`.
fn rows(titles: &[&str]) -> SpreadsheetCards {
    SpreadsheetCards {
        columns: vec![ImportColumn::New {
            column: 1,
            name: "Note".to_owned(),
            property_type: PropertyType::Text,
        }],
        rows: titles
            .iter()
            .zip(2..)
            .map(|(title, row)| ImportRow {
                row,
                title: (*title).to_owned(),
                body: None,
                cells: vec![format!("note of {title}")],
            })
            .collect(),
    }
}

async fn card_titles(store: &Store, board_id: &str) -> Vec<String> {
    let listed = store
        .get_listed_blocks(&BlockFilter::container(board_id), Previews::Without)
        .await
        .expect("the board's blocks are listed");
    let mut titles: Vec<String> = listed
        .into_iter()
        .map(|listed| listed.block.title)
        .collect();
    titles.sort();
    titles
}

#[tokio::test]
async fn a_plan_is_stored_only_against_the_properties_it_was_made_for() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id,
        visibility: ContainerVisibility::Private,
        title: "board".to_owned(),
        card_properties: vec![property("stage", "Stage")],
        ..Container::default()
    };
    test.insert_container(&mut board, &user_id)
        .await
        .expect("the board is stored");
    let planned_against = board.card_properties.clone();
    let plan = plan_cards(
        &board.id,
        &planned_against,
        rows(&["a", "b"]),
        NewOptions::Added,
    )
    .expect("the rows make cards");

    // The properties change between the plan and the write: nothing is stored.
    board.card_properties.push(property("owner", "Owner"));
    test.insert_container(&mut board, &user_id)
        .await
        .expect("the board is stored again");
    let stale = test
        .append_planned_cards(&board.id, &planned_against, plan.clone(), &user_id)
        .await
        .expect("the write answers");
    assert_eq!(stale, None);
    assert_eq!(card_titles(&test, &board.id).await, Vec::<String>::new());

    // Planned again against the properties as they are, it is stored whole.
    let now = board.card_properties.clone();
    let plan = plan_cards(&board.id, &now, rows(&["a", "b"]), NewOptions::Added)
        .expect("the rows make cards");
    let appended = test
        .append_planned_cards(&board.id, &now, plan, &user_id)
        .await
        .expect("the write answers")
        .expect("the properties are those planned against");
    assert!(appended.properties_changed);
    assert_eq!(appended.board.card_properties.len(), 3);
    assert_eq!(card_titles(&test, &board.id).await, ["a", "b"]);

    // A plan of no cards stores nothing, not the property it would add either.
    let now = appended.board.card_properties.clone();
    let none = plan_cards(&board.id, &now, rows(&[]), NewOptions::Added).expect("no rows");
    let appended = test
        .append_planned_cards(&board.id, &now, none, &user_id)
        .await
        .expect("the write answers")
        .expect("the properties are those planned against");
    assert!(!appended.properties_changed);
    assert_eq!(appended.board.card_properties, now);
    let stored = test
        .get_container(&board.id)
        .await
        .expect("the board is there");
    assert_eq!(stored.card_properties, now);
}
