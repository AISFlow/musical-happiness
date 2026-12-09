//! Two-way relations whose other board went to the trash, and the names of the
//! reciprocal properties of pairs that stay.

use fvoci_model::{Container, new_id};
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WS, TestServer};

/// A board paired with one that went to the trash stays in its editors' hands: the links
/// of its cards are cleared, another of its properties is paired, and the property of
/// the gone pair is deleted, none of which asks anything of a board that is not there.
/// When the board comes back, its stale half gives the first board nothing back.
#[tokio::test]
async fn a_board_paired_with_a_trashed_board_stays_editable() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let epics = board(&ts, "Epics").await;
    let issues = board(&ts, "Issues").await;
    let people = board(&ts, "People").await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    pair(&ts, &epics.id, &prop_ab, &issues.id, &prop_ba, "Issues")
        .await
        .check_ok();
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    ts.client
        .patch(
            &format!("{TEST_WS}/cards/{epic}"),
            &json!({"updatedProperties": { &prop_ab: [{"card": issue}] }}),
        )
        .await
        .check_ok();
    ts.client
        .delete(&format!("{TEST_WS}/containers/{}", issues.id))
        .await
        .check_no_content();

    ts.client
        .patch(
            &format!("{TEST_WS}/cards/{epic}"),
            &json!({"deletedProperties": [prop_ab]}),
        )
        .await
        .check_ok();
    let (to_people, from_people) = (new_id(), new_id());
    pair(
        &ts,
        &epics.id,
        &to_people,
        &people.id,
        &from_people,
        "People",
    )
    .await
    .check_ok();
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", epics.id),
            &json!({"deletedCardProperties": [prop_ab]}),
        )
        .await
        .check_ok();

    ts.client
        .post(
            &format!("{TEST_WS}/containers/{}/restore", issues.id),
            &json!({}),
        )
        .await
        .check_ok();
    // A write of the restored board's half, its pairing as it was, makes nothing on
    // the board that let go of its own half.
    pair(&ts, &issues.id, &prop_ba, &epics.id, &prop_ab, "Epics")
        .await
        .check_ok();
    let after = container(&ts, &epics.id).await;
    let ids: Vec<&str> = after
        .card_properties
        .iter()
        .map(|property| property.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [to_people.as_str()],
        "the deleted property stays deleted"
    );
    ts.teardown().await;
}

/// The name given for the reciprocal property of a pair that stays renames it: the
/// field the pairing is edited in names it whether or not the pair is new.
#[tokio::test]
async fn the_reciprocal_property_of_a_pair_is_renamed_as_asked() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let epics = board(&ts, "Epics").await;
    let issues = board(&ts, "Issues").await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    for name in ["Parent epic", "Epic"] {
        let patch = ts
            .client
            .patch(
                &format!("{TEST_WS}/containers/{}", epics.id),
                &json!({
                    "updatedCardProperties": [{
                        "id": prop_ab, "name": "Issues", "type": "relation",
                        "pairedBoardId": issues.id, "pairedPropertyId": prop_ba,
                    }],
                    "pairedPropertyNames": { &prop_ab: name },
                }),
            )
            .await;
        patch.check_ok();
        let reciprocal = container(&ts, &issues.id).await;
        let names: Vec<&str> = reciprocal
            .card_properties
            .iter()
            .map(|property| property.name.as_str())
            .collect();
        assert_eq!(names, [name], "the reciprocal property is named {name:?}");
    }
    ts.teardown().await;
}

async fn board(ts: &TestServer, title: &str) -> Container {
    ts.client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": title, "visibility": "private"}),
        )
        .await
        .created_json()
}

async fn container(ts: &TestServer, id: &str) -> Container {
    ts.client
        .get(&format!("{TEST_WS}/containers/{id}"))
        .await
        .ok_json()
}

async fn card(ts: &TestServer, board_id: &str) -> String {
    let card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "card"}),
        )
        .await
        .created_json();
    card["id"].as_str().expect("card id").to_owned()
}

/// Pairs `prop` of `board_id` with `other_prop` of `other_board`, the property `name`d.
async fn pair(
    ts: &TestServer,
    board_id: &str,
    prop: &str,
    other_board: &str,
    other_prop: &str,
    name: &str,
) -> crate::common::ApiResponse {
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{board_id}"),
            &json!({"updatedCardProperties": [{
                "id": prop, "name": name, "type": "relation",
                "pairedBoardId": other_board, "pairedPropertyId": other_prop,
            }]}),
        )
        .await
}
