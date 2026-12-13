//! The formulas and rollups of a board, as the server computes them: one value for
//! every reader, the same in the API, the CSV export and MCP; a definition that would
//! loop, or names what is not there, refused with its reason when it is saved; a
//! formula tried before it is saved; and nothing of a board for whoever may not read it.

use fvoci_model::{Card, Container};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::board_snapshot::make_guest;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::markdown_export::{entry_bytes, exported};

fn properties() -> Value {
    json!([
        {"id": "est", "name": "Estimate", "type": "number", "options": []},
        {"id": "double", "name": "Double", "type": "formula", "options": [],
         "formula": "prop(\"Estimate\") * 2"},
        {"id": "ratio", "name": "Ratio", "type": "formula", "options": [],
         "formula": "10 / prop(\"Estimate\")"},
        {"id": "kids", "name": "Kids", "type": "rollup", "options": [],
         "rollup": {"source": "subCards", "aggregate": "count"}},
        {"id": "kidsum", "name": "Kid estimates", "type": "rollup", "options": [],
         "rollup": {"source": "subCards", "aggregate": "sum", "propertyId": "est"}},
    ])
}

async fn board(ts: &TestServer, title: &str) -> Container {
    ts.client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "private",
                "title": title,
                "cardProperties": properties(),
            }),
        )
        .await
        .created_json()
}

async fn card(ts: &TestServer, board_id: &str, body: &Value) -> Card {
    ts.client
        .post(&format!("{TEST_WS}/boards/{board_id}/cards"), body)
        .await
        .created_json()
}

fn computed_path(board_id: &str) -> String {
    format!("{TEST_WS}/boards/{board_id}/computed")
}

#[tokio::test]
async fn a_board_computes_its_formulas_and_rollups_once_for_api_and_csv() {
    let ts = Setup::native().start().await.init_basic().await;
    let made = board(&ts, "Plan").await;
    let parent = card(
        &ts,
        &made.id,
        &json!({"title": "Parent", "properties": {"est": "3"}}),
    )
    .await;
    let child = json!({"title": "Child", "parentId": parent.id, "properties": {"est": "0"}});
    let child = card(&ts, &made.id, &child).await;
    let computed: Value = ts.client.get(&computed_path(&made.id)).await.ok_json();
    let of_parent = &computed["cards"][&parent.id];
    assert_eq!(of_parent["double"], json!({"type": "number", "value": 6.0}));
    assert_eq!(of_parent["kids"], json!({"type": "number", "value": 1.0}));
    assert_eq!(of_parent["kidsum"], json!({"type": "number", "value": 0.0}));
    let of_child = &computed["cards"][&child.id];
    assert_eq!(
        of_child["ratio"],
        json!({"type": "error", "value": "divisionByZero"}),
        "a division by zero is an error of the cell, not of the board"
    );

    let response = exported(&ts.client, &made.id).await;
    response.check_ok();
    let files = entry_bytes(&response);
    let csv = files
        .get("Plan/board.csv")
        .expect("board.csv in the export");
    assert!(csv.starts_with(&[0xEF, 0xBB, 0xBF]), "a byte order mark");
    let text = std::str::from_utf8(&csv[3..]).expect("UTF-8");
    let mut lines = text.split("\r\n");
    assert_eq!(
        lines.next(),
        Some("Number,Title,Estimate,Double,Ratio,Kids,Kid estimates")
    );
    let rows: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    assert!(rows.contains(&"1,Parent,3,6,3.3333333333,1,0"), "{rows:?}");
    let child_row = rows.iter().find(|row| row.starts_with("2,Child,0,0,,0"));
    assert!(child_row.is_some(), "an error is an empty cell: {rows:?}");
    ts.teardown().await;
}

#[tokio::test]
async fn a_definition_that_loops_or_names_nothing_is_refused_with_its_reason() {
    let ts = Setup::native().start().await.init_basic().await;
    let made = board(&ts, "Plan").await;
    let path = format!("{TEST_WS}/containers/{}", made.id);
    let looping = json!({"updatedCardProperties": [
        {"id": "double", "name": "Double", "type": "formula", "options": [],
         "formula": "prop(\"Ratio\") + 1"},
        {"id": "ratio", "name": "Ratio", "type": "formula", "options": [],
         "formula": "prop(\"Double\") * 2"},
    ]});
    let refused = ts.client.patch(&path, &looping).await;
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        refused.value()
    );
    assert_eq!(refused.value()["reason"], json!("computed_cycle"));

    let nothing = json!({"updatedCardProperties": [
        {"id": "double", "name": "Double", "type": "formula", "options": [],
         "formula": "prop(\"Nowhere\")"},
    ]});
    let refused = ts.client.patch(&path, &nothing).await;
    assert_eq!(refused.value()["reason"], json!("invalid_formula"));

    let gone = json!({"deletedCardProperties": ["est"]});
    let refused = ts.client.patch(&path, &gone).await;
    assert_eq!(
        refused.value()["reason"],
        json!("invalid_formula"),
        "a property a formula reads is not deleted from under it"
    );

    let summed_text = json!({"updatedCardProperties": [
        {"id": "kidsum", "name": "Kid estimates", "type": "rollup", "options": [],
         "rollup": {"source": "subCards", "aggregate": "sum", "propertyId": "double"}},
        {"id": "est", "name": "Estimate", "type": "text", "options": []},
    ]});
    let refused = ts.client.patch(&path, &summed_text).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    let extra: Vec<Value> = (0..fvoci_model::computed::MAX_COMPUTED_PROPERTIES)
        .map(|index| {
            json!({
                "id": format!("extra{index}"),
                "name": format!("Extra {index}"),
                "type": "formula",
                "options": [],
                "formula": "1",
            })
        })
        .collect();
    let refused = ts
        .client
        .patch(&path, &json!({"updatedCardProperties": extra}))
        .await;
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        refused.value()
    );
    assert_eq!(
        refused.value()["limit"],
        json!(fvoci_model::computed::MAX_COMPUTED_PROPERTIES)
    );
    ts.teardown().await;
}

#[tokio::test]
async fn a_formula_is_tried_on_the_board_before_it_is_saved() {
    let ts = Setup::native().start().await.init_basic().await;
    let made = board(&ts, "Plan").await;
    let first = card(
        &ts,
        &made.id,
        &json!({"title": "A", "properties": {"est": "4"}}),
    )
    .await;
    let path = format!("{TEST_WS}/boards/{}/formula-preview", made.id);
    let tried: Value = ts
        .client
        .post(&path, &json!({"formula": "prop(\"Estimate\") + 1"}))
        .await
        .ok_json();
    assert_eq!(tried["valueType"], json!("number"));
    assert_eq!(
        tried["values"][&first.id],
        json!({"type": "number", "value": 5.0})
    );
    let broken: Value = ts
        .client
        .post(&path, &json!({"formula": "prop(Estimate"}))
        .await
        .ok_json();
    assert!(broken.get("valueType").is_none(), "{broken}");
    assert_eq!(
        broken["error"],
        json!({"kind": "syntax", "at": 5}),
        "a kind and a place, and no prose"
    );
    let mixed: Value = ts
        .client
        .post(&path, &json!({"formula": "prop(\"Estimate\") + \"x\""}))
        .await
        .ok_json();
    assert_eq!(
        mixed["error"],
        json!({"kind": "typeMismatch", "at": 19, "expected": "number", "found": "text"}),
        "a mismatch names the types it met"
    );
    let looping: Value = ts
        .client
        .post(
            &path,
            &json!({"propertyId": "double", "formula": "prop(\"Double\")"}),
        )
        .await
        .ok_json();
    assert_eq!(
        looping["error"],
        json!({"kind": "cycle", "at": 0}),
        "cycle carries no prose"
    );
    for (formula, expected_error) in [
        ("nope(1)", json!({"kind": "unknownFunction", "at": 0})),
        ("abs(1, 2)", json!({"kind": "arity", "at": 0})),
        (
            "prop(\"Missing\")",
            json!({"kind": "unknownProperty", "at": 0}),
        ),
    ] {
        let answered: Value = ts
            .client
            .post(&path, &json!({"formula": formula}))
            .await
            .ok_json();
        assert_eq!(answered["error"], expected_error, "{formula}");
    }
    ts.teardown().await;
}

/// The first formula of a board is tried on the board as it is: its properties and
/// cards are read though nothing on it computes yet. A number property's text counts by
/// the number it begins with, as the web app reads it.
#[tokio::test]
async fn the_first_formula_of_a_board_is_tried_on_its_properties_and_cards() {
    let ts = Setup::native().start().await.init_basic().await;
    let made: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "private",
                "title": "Weights",
                "cardProperties": [
                    {"id": "est", "name": "Estimate", "type": "number", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    let heavy = card(
        &ts,
        &made.id,
        &json!({"title": "A", "properties": {"est": "12 kg"}}),
    )
    .await;
    let path = format!("{TEST_WS}/boards/{}/formula-preview", made.id);
    for (formula, value) in [("prop(\"Estimate\") * 2", 24.0), ("1 + 1", 2.0)] {
        let tried: Value = ts
            .client
            .post(&path, &json!({"formula": formula}))
            .await
            .ok_json();
        assert!(tried.get("error").is_none(), "{formula}: {tried}");
        assert_eq!(
            tried["values"][&heavy.id],
            json!({"type": "number", "value": value}),
            "{formula}"
        );
    }
    ts.teardown().await;
}

#[tokio::test]
async fn whoever_may_not_read_the_board_is_told_nothing_it_computes() {
    let ts = Setup::native().start().await.init_basic().await;
    let made = board(&ts, "Private plan").await;
    card(
        &ts,
        &made.id,
        &json!({"title": "A", "properties": {"est": "4"}}),
    )
    .await;
    let member = ts.client2.me().await.id;
    let refused = ts.client2.get(&computed_path(&made.id)).await;
    assert!(
        matches!(
            refused.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "a member not on a private board: {:?}",
        refused.status
    );
    make_guest(&ts, &member).await;
    ts.client2
        .get(&computed_path(&made.id))
        .await
        .check_not_found();
    ts.client2
        .post(
            &format!("{TEST_WS}/boards/{}/formula-preview", made.id),
            &json!({"formula": "1"}),
        )
        .await
        .check_not_found();
    ts.teardown().await;
}
