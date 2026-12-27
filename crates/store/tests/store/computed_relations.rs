//! What the rollups of a board gather of the cards its relations name on other boards:
//! only of the boards of its workspace that whoever reads them reads.

use fvoci_model::computed::{BoardSource, zone_of};
use fvoci_model::formula::{Clock, ComputedValue, FormulaFault};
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

/// What `source` computes of its card `card`, by property.
fn values(source: &BoardSource, card: &str) -> Vec<(String, ComputedValue)> {
    let zone = zone_of(&TimeZone::default());
    let clock = Clock {
        now: 0,
        zone: &zone,
    };
    let computed = source.evaluate(clock).expect("a stored board computes");
    let values = computed.cards.get(card).cloned().unwrap_or_default();
    values.into_iter().collect()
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
            .map(|(id, number)| (id.to_owned(), ComputedValue::Number(number)))
            .collect();
        assert_eq!(values(&source, &card), comes_to);
        let of_cards = test
            .board_source_of_cards(&home, source.cards.clone(), user)
            .await
            .expect("the linked cards are read");
        assert_eq!(of_cards, source, "an export computes what the board shows");
    }
    test.teardown().await;
}

#[tokio::test]
async fn the_boards_gathered_of_share_one_bound_that_links_to_no_card_do_not_spend() {
    let test = common::setup().await;
    let owner = common::user(&test, "rollup-bound").await;
    let here = common::workspace_of(&test, &[&owner]).await;
    let here = (&*here, &*owner);
    let first = board(&test, here, ContainerVisibility::Open, Vec::new()).await;
    let second = board(&test, here, ContainerVisibility::Open, Vec::new()).await;
    assert!(first.id < second.id, "boards are read in this order");
    let more = [
        rolled_up("first", &first)[..2].to_vec(),
        rolled_up("second", &second),
    ];
    let home = board(&test, here, ContainerVisibility::Open, more.concat()).await;
    let home_card = card(&test, &home, &owner, json!({})).await;
    let mut seeds = Vec::new();
    for board in [&first, &second] {
        let fields = json!({ "properties": { COST: "1" } });
        seeds.push(card(&test, board, &owner, fields).await);
    }

    let read = |cards: f64| ComputedValue::Number(cards);
    let too_many = || ComputedValue::Error(FormulaFault::TooManyLinks);
    // How many cards each board gets, how many links of the first name none, and what
    // the two come to: a bound of 10,000 cards, and one of 50,000 names.
    for (step, (cards, stale, of_first, of_second)) in [
        ([5_999, 3_999], 2_000, read(6_000.0), read(4_000.0)),
        ([0, 1], 2_000, read(6_000.0), too_many()),
        ([0, 0], 50_000, too_many(), read(4_001.0)),
    ]
    .into_iter()
    .enumerate()
    {
        for (seed, count) in seeds.iter().zip(cards) {
            test.execute_unchecked(&format!(
                "INSERT INTO blocks SELECT (jsonb_populate_record(b, jsonb_build_object('id', \
                 gen_random_uuid(), 'number', {step} * 10000 + 1000 + g))).* \
                 FROM blocks AS b, generate_series(1, {count}) AS g WHERE b.id = '{seed}'"
            ))
            .await
            .expect("more cards");
        }
        let links = |board: &Container, stale: i32| {
            format!(
                "(SELECT jsonb_agg(jsonb_build_object('card', id)) FROM (SELECT id FROM blocks \
                 WHERE container_id = '{}' UNION ALL SELECT gen_random_uuid() \
                 FROM generate_series(1, {stale})) AS named)",
                board.id
            )
        };
        test.execute_unchecked(&format!(
            "UPDATE blocks SET fields = jsonb_build_object('properties', \
             jsonb_build_object('first', {}, 'second', {})) WHERE id = '{home_card}'",
            links(&first, stale),
            links(&second, 0),
        ))
        .await
        .expect("the links are stored");
        let (source, _) = test
            .board_computed_source(&home.id, &owner)
            .await
            .expect("the board is read");
        let comes_to = [
            ("first count", of_first),
            ("second count", of_second.clone()),
            ("second sum", of_second),
        ];
        let comes_to = comes_to.map(|(id, value)| (id.to_owned(), value));
        assert_eq!(values(&source, &home_card), comes_to, "step {step}");
    }
    test.teardown().await;
}
