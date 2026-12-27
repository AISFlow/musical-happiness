//! What the rollups of a board gather of the cards its relations name on other boards:
//! only of the boards of its workspace that whoever reads them reads.

use fvoci_model::computed::{BoardSource, zone_of};
use fvoci_model::formula::{Clock, ComputedValue};
use fvoci_model::{
    Block, BlockType, CardPropertyDefinition, Container, ContainerKind, ContainerVisibility,
    PropertyType, TimeZone, new_id,
};
use serde_json::{Value, json};

use crate::common::{self, TestStore};

const COST: &str = "cost";

/// A board with the property `cost` and what `more` adds, whose one member is `owner`.
async fn board(
    test: &TestStore,
    (workspace_id, owner): (&str, &str),
    visibility: ContainerVisibility,
    more: Vec<CardPropertyDefinition>,
) -> Container {
    let mut cost = vec![CardPropertyDefinition::new(
        COST,
        COST,
        PropertyType::Number,
    )];
    cost.extend(more);
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility,
        kind: ContainerKind::Board,
        card_properties: cost,
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, owner)
        .await
        .expect("the board is stored");
    board
}

/// A card of `board` with the values `properties`, and its identifier.
async fn card(test: &TestStore, board: &Container, owner: &str, fields: Value) -> String {
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        fields: serde_json::from_value(fields).expect("an object"),
        ..Block::default()
    };
    test.insert_block(&mut card, owner)
        .await
        .expect("the card is stored");
    card.id
}

/// The relation `name` with `paired`, and the count and the sum of what it names.
fn rolled_up(name: &str, paired: &Container) -> Vec<CardPropertyDefinition> {
    let rollup = |aggregate: &str, read: Value| {
        let mut settings =
            json!({ "source": "relation", "relationPropertyId": name, "aggregate": aggregate });
        if read.is_string() {
            settings["propertyId"] = read;
        }
        let id = format!("{name} {aggregate}");
        CardPropertyDefinition {
            rollup: Some(serde_json::from_value(settings).expect("settings")),
            ..CardPropertyDefinition::new(&id, &id, PropertyType::Rollup)
        }
    };
    let relation = CardPropertyDefinition {
        paired_board_id: Some(paired.id.clone()),
        ..CardPropertyDefinition::new(name, name, PropertyType::Relation)
    };
    vec![
        relation,
        rollup("count", Value::Null),
        rollup("sum", json!(COST)),
    ]
}

/// What `source` computes of its card `card`: `(property, number)`, by property.
fn numbers(source: &BoardSource, card: &str) -> Vec<(String, f64)> {
    let zone = zone_of(&TimeZone::default());
    let clock = Clock {
        now: 0,
        zone: &zone,
    };
    let computed = source.evaluate(clock).expect("a stored board computes");
    let values = computed.cards.get(card).cloned().unwrap_or_default();
    let number = |(id, value)| match value {
        ComputedValue::Number(number) => (id, number),
        other => panic!("{id} is no number: {other:?}"),
    };
    values.into_iter().map(number).collect()
}

#[tokio::test]
async fn a_rollup_of_linked_cards_tells_nothing_of_a_board_its_reader_does_not_read() {
    let test = common::setup().await;
    let owner = common::user(&test, "rollup-owner").await;
    let reader = common::user(&test, "rollup-reader").await;
    let here = common::workspace_of(&test, &[&owner, &reader]).await;
    let away = common::workspace_of(&test, &[&owner, &reader]).await;
    let (here, away) = ((&*here, &*owner), (&*away, &*owner));

    let open = board(&test, here, ContainerVisibility::Open, Vec::new()).await;
    let private = board(&test, here, ContainerVisibility::Private, Vec::new()).await;
    let elsewhere = board(&test, away, ContainerVisibility::Open, Vec::new()).await;
    let costs = |cost: &str| json!({ "properties": { COST: cost } });
    let template = json!({ "isTemplate": true, "properties": { COST: "1000" } });
    let mut links = Vec::new();
    for (board, fields) in [
        (&open, costs("2")),
        (&open, costs("4")),
        (&open, template),
        (&private, costs("100")),
        (&elsewhere, costs("7")),
    ] {
        links.push(json!({ "card": card(&test, board, &owner, fields).await }));
    }
    let more = [
        ("open", &open),
        ("private", &private),
        ("elsewhere", &elsewhere),
    ];
    let more = more.map(|(name, paired)| rolled_up(name, paired)).concat();
    let home = board(&test, here, ContainerVisibility::Open, more).await;
    let card = card(&test, &home, &owner, json!({})).await;
    // Every relation names every card, past the checks of a write: what is read is held
    // by the reading alone, and a card counts only where its relation leads.
    let linked = json!({ "open": links, "private": links, "elsewhere": links });
    let fields = json!({ "properties": linked });
    test.execute_unchecked(&format!(
        "UPDATE blocks SET fields = '{fields}'::jsonb WHERE id = '{card}'"
    ))
    .await
    .expect("the links are stored");

    let of_open = [("open count", 2.0), ("open sum", 6.0)];
    let of_private = [("private count", 1.0), ("private sum", 100.0)];
    for (user, comes_to) in [
        (&owner, [of_open, of_private].concat()),
        (&reader, of_open.to_vec()),
    ] {
        let (source, _) = test
            .board_computed_source(&home.id, user)
            .await
            .expect("the board is read");
        let comes_to: Vec<_> = comes_to
            .into_iter()
            .map(|(id, number)| (id.to_owned(), number))
            .collect();
        assert_eq!(numbers(&source, &card), comes_to);
        let of_cards = test
            .board_source_of_cards(&home, source.cards.clone(), user)
            .await
            .expect("the linked cards are read");
        assert_eq!(of_cards, source, "an export computes what the board shows");
    }
    test.teardown().await;
}
