//! Two-way relations: a pair whose other board went to the trash, the names of the
//! reciprocal properties of pairs that stay, links a pair made anew already had, and
//! the links of cards written by duplication or set back, which are linked back on the
//! paired board as a patch's are.

use fvoci_model::{Container, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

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

/// A card whose two-way links name cards of a board in the trash is still duplicated and
/// set back: the board that is not there is asked nothing and written nothing.
#[tokio::test]
async fn a_card_paired_with_a_trashed_board_is_duplicated_and_set_back() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (epics, issues, prop_ab, _) = paired_boards(&ts).await;
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    link(&ts, &epic, &prop_ab, &[&issue]).await;
    ts.client
        .delete(&format!("{TEST_WS}/containers/{}", issues.id))
        .await
        .check_no_content();

    let copy: Value = ts
        .client
        .post_empty(&format!(
            "{TEST_WS}/boards/{}/cards/{epic}/duplicate",
            epics.id
        ))
        .await
        .created_json();
    assert_eq!(
        links(&ts, copy["id"].as_str().expect("an id"), &prop_ab).await,
        [issue.as_str()]
    );
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards/batch-revert", epics.id),
            &json!({"cards": [
                {"cardId": epic, "updatedProperties": { &prop_ab: [{"card": issue}] }},
            ]}),
        )
        .await
        .check_ok();
    ts.teardown().await;
}

/// A duplicated card is linked back from the cards its two-way links name, as the card
/// it copies is.
#[tokio::test]
async fn a_duplicated_card_is_linked_back_from_the_cards_it_links() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (epics, issues, prop_ab, prop_ba) = paired_boards(&ts).await;
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    link(&ts, &epic, &prop_ab, &[&issue]).await;

    let copy: Value = ts
        .client
        .post_empty(&format!(
            "{TEST_WS}/boards/{}/cards/{epic}/duplicate",
            epics.id
        ))
        .await
        .created_json();
    let copy = copy["id"].as_str().expect("the copy's identifier");
    assert_eq!(links(&ts, copy, &prop_ab).await, [issue.as_str()]);
    let mut back = links(&ts, &issue, &prop_ba).await;
    back.sort_unstable();
    let mut both = [epic.clone(), copy.to_owned()];
    both.sort_unstable();
    assert_eq!(
        back, both,
        "the issue links back to the epic and to its copy"
    );
    ts.teardown().await;
}

/// A card set back to the links it had (an undo) is linked back from them again.
#[tokio::test]
async fn a_card_set_back_is_linked_back_as_it_was() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (epics, issues, prop_ab, prop_ba) = paired_boards(&ts).await;
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    link(&ts, &epic, &prop_ab, &[&issue]).await;
    link(&ts, &epic, &prop_ab, &[]).await;
    assert_eq!(links(&ts, &issue, &prop_ba).await, Vec::<String>::new());

    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards/batch-revert", epics.id),
            &json!({"cards": [
                {"cardId": epic, "updatedProperties": { &prop_ab: [{"card": issue}] }},
            ]}),
        )
        .await
        .check_ok();
    assert_eq!(links(&ts, &issue, &prop_ba).await, [epic.as_str()]);
    ts.teardown().await;
}

/// A card that repeats, completed by a move to the column of done, makes its next card,
/// which keeps the card's two-way links: the cards they name link back to it, as they do
/// to the next card a patch makes. A rule that would complete it, on a change of the card
/// or on a comment, is refused and makes none (`PlanRefusal::CompletesRepeating`): the links
/// stay two-way.
#[tokio::test]
async fn a_next_card_made_by_a_move_is_linked_back_and_a_rule_makes_none() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let projects = board(&ts, "Projects").await;
    let tasks = recurring_board(&ts).await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    pair(&ts, &tasks, &prop_ab, &projects.id, &prop_ba, "Projects")
        .await
        .check_ok();
    for trigger in [
        json!({"type": "propertyChanged", "propertyId": "kind", "to": "bug"}),
        json!({"type": "commentAdded"}),
    ] {
        let rule = json!({"name": "Close", "trigger": trigger, "actions": [
            {"type": "moveToColumn", "propertyId": "status", "optionId": "done"},
        ]});
        let rules = format!("{TEST_WS}/boards/{tasks}/automations");
        ts.client.post(&rules, &rule).await.check_created();
    }
    let view = crate::card_moves::view_of(&ts.client, &tasks).await;
    let moves = format!("{TEST_WS}/boards/{tasks}/views/{view}/card-moves");
    for how in ["move", "rule", "comment"] {
        let project = card(&ts, &projects.id).await;
        let task = recurring_card(&ts, &tasks).await;
        link(&ts, &task, &prop_ab, &[&project]).await;
        match how {
            "move" => {
                let to_done =
                    json!({"cardIds": [task], "groupPropertyId": "status", "groupValue": "done"});
                ts.client.post(&moves, &to_done).await.check_ok();
            }
            "rule" => {
                let bug = json!({"updatedProperties": {"kind": "bug"}});
                let path = format!("{TEST_WS}/cards/{task}");
                ts.client.patch(&path, &bug).await.check_ok();
            }
            _ => {
                let said = json!({"body": {"type": "doc", "content": [{"type": "paragraph",
                    "content": [{"type": "text", "text": "Done"}]}]}});
                let comments = format!("{TEST_WS}/boards/{tasks}/cards/{task}/comments");
                ts.client.post(&comments, &said).await.check_created();
            }
        }
        let done: Value = ts
            .client
            .get(&format!("{TEST_WS}/cards/{task}"))
            .await
            .ok_json();
        let mut linked = vec![task.clone()];
        if how == "move" {
            let next = done["recurredTo"]
                .as_str()
                .unwrap_or_else(|| panic!("the task names its next card: {done}"));
            assert_eq!(links(&ts, next, &prop_ab).await, [project.as_str()]);
            linked.push(next.to_owned());
        } else {
            assert_eq!(
                done["recurredTo"],
                Value::Null,
                "{how}: no next card: {done}"
            );
        }
        let mut back = links(&ts, &project, &prop_ba).await;
        back.sort_unstable();
        linked.sort_unstable();
        assert_eq!(back, linked, "{how}: the project links back to each");
    }
    ts.teardown().await;
}

/// A move may not group cards by a relation: its value would be written without the
/// checks of the boards a relation names, and a two-way one without its links back.
#[tokio::test]
async fn a_move_may_not_give_cards_a_relation_value() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (epics, issues, prop_ab, prop_ba) = paired_boards(&ts).await;
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    let view = crate::card_moves::view_of(&ts.client, &epics.id).await;
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/views/{view}/card-moves", epics.id),
            &json!({"cardIds": [epic], "groupPropertyId": prop_ab,
                    "groupValue": [{"card": issue}]}),
        )
        .await
        .check_status(StatusCode::BAD_REQUEST);
    assert_eq!(links(&ts, &epic, &prop_ab).await, Vec::<String>::new());
    assert_eq!(links(&ts, &issue, &prop_ba).await, Vec::<String>::new());
    ts.teardown().await;
}

/// Turning a relation that holds links into a two-way one links them back: the pair is
/// two-way for the links made before it as well.
#[tokio::test]
async fn pairing_a_relation_that_holds_links_links_them_back() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let epics = board(&ts, "Epics").await;
    let issues = board(&ts, "Issues").await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", epics.id),
            &json!({"updatedCardProperties": [{
                "id": prop_ab, "name": "Issues", "type": "relation", "pairedBoardId": issues.id,
            }]}),
        )
        .await
        .check_ok();
    let epic = card(&ts, &epics.id).await;
    let issue = card(&ts, &issues.id).await;
    link(&ts, &epic, &prop_ab, &[&issue]).await;

    pair(&ts, &epics.id, &prop_ab, &issues.id, &prop_ba, "Issues")
        .await
        .check_ok();
    assert_eq!(links(&ts, &issue, &prop_ba).await, [epic.as_str()]);
    ts.teardown().await;
}

/// Turning two-way off and on again pairs the property left behind on the other board,
/// whatever new identifier the request names: the board gets no second one.
#[tokio::test]
async fn turning_two_way_off_and_on_again_pairs_the_same_property() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (epics, issues, prop_ab, prop_ba) = paired_boards(&ts).await;
    let one_way = json!({"updatedCardProperties": [{
        "id": prop_ab, "name": "Issues", "type": "relation", "pairedBoardId": issues.id,
    }]});
    ts.client
        .patch(&format!("{TEST_WS}/containers/{}", epics.id), &one_way)
        .await
        .check_ok();
    pair(&ts, &epics.id, &prop_ab, &issues.id, &new_id(), "Issues")
        .await
        .check_ok();

    let ids: Vec<String> = container(&ts, &issues.id)
        .await
        .card_properties
        .into_iter()
        .map(|property| property.id)
        .collect();
    assert_eq!(ids, [prop_ba.as_str()], "one reciprocal property, the same");
    let own = container(&ts, &epics.id).await.card_properties;
    assert_eq!(own[0].paired_property_id.as_deref(), Some(prop_ba.as_str()));
    ts.teardown().await;
}

/// Epics and Issues, paired through `(prop_ab, prop_ba)`.
async fn paired_boards(ts: &TestServer) -> (Container, Container, String, String) {
    let epics = board(ts, "Epics").await;
    let issues = board(ts, "Issues").await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    pair(ts, &epics.id, &prop_ab, &issues.id, &prop_ba, "Issues")
        .await
        .check_ok();
    (epics, issues, prop_ab, prop_ba)
}

/// Sets the links of `card_id`'s `prop` to `cards`.
async fn link(ts: &TestServer, card_id: &str, prop: &str, cards: &[&str]) {
    let value: Vec<Value> = cards.iter().map(|card| json!({"card": card})).collect();
    ts.client
        .patch(
            &format!("{TEST_WS}/cards/{card_id}"),
            &json!({"updatedProperties": { prop: value }}),
        )
        .await
        .check_ok();
}

/// The cards `card_id`'s `prop` links, in their order.
async fn links(ts: &TestServer, card_id: &str, prop: &str) -> Vec<String> {
    let card: Value = ts
        .client
        .get(&format!("{TEST_WS}/cards/{card_id}"))
        .await
        .ok_json();
    card["properties"][prop].as_array().map_or_default(|items| {
        items
            .iter()
            .filter_map(|item| item["card"].as_str().map(str::to_owned))
            .collect()
    })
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

/// A board whose cards may repeat: `done` of its `status` completes them, and `due` is
/// their due date. Its cards have a `kind` as well.
async fn recurring_board(ts: &TestServer) -> String {
    let options = |ids: &[&str]| -> Vec<Value> {
        ids.iter()
            .map(|id| json!({"id": id, "label": id}))
            .collect()
    };
    let made: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": "Tasks",
                "cardProperties": [
                    {"id": "status", "name": "Status", "type": "select",
                     "options": options(&["todo", "done"])},
                    {"id": "kind", "name": "Kind", "type": "select", "options": options(&["bug"])},
                    {"id": "due", "name": "Due", "type": "date", "options": []},
                ],
                "doneWhen": {"propertyId": "status", "optionIds": ["done"]},
                "dueDatePropertyId": "due",
            }),
        )
        .await
        .created_json();
    made["id"]
        .as_str()
        .expect("the board's identifier")
        .to_owned()
}

/// A card of [`recurring_board`] that repeats every week, to do.
async fn recurring_card(ts: &TestServer, board_id: &str) -> String {
    let card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "weekly", "recurrence": {"every": 1, "unit": "week", "anchor": "due"},
                    "properties": {"status": "todo", "due": {"from": "2099-01-15"}}}),
        )
        .await
        .created_json();
    card["id"].as_str().expect("card id").to_owned()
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
