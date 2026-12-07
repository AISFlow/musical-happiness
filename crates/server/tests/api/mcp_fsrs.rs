//! MCP integration tests for `list_due_review_cards`, `create_review_card`, and
//! `get_study_unit_links`.

use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::api_tokens::agent_writing;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::mcp::{agent_of, called, refused};

async fn seed_course_unit_with_pdf(client: &Client) -> (String, String, String) {
    let course_id = client
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "private", "title": "Algorithms 101"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("course id")
        .to_owned();
    let unit_val = client
        .post(
            &format!("{TEST_WS}/courses/{course_id}/units"),
            &json!({"kind": "unit", "title": "Dynamic Programming"}),
        )
        .await
        .value();
    let unit_id = unit_val["id"].as_str().expect("unit id").to_owned();
    let read_at = unit_val["updatedAt"].as_i64().expect("updatedAt");
    let pdf = Part::bytes(b"%PDF-1.4\n%dp\n".to_vec()).file_name("dp-notes.pdf");
    let upload = Client::send(
        client
            .request(
                Method::POST,
                &format!("{TEST_WS}/containers/{course_id}/files"),
            )
            .multipart(Form::new().part("file", pdf)),
    )
    .await;
    upload.check_created();
    let file_id = upload.value()["fileId"]
        .as_str()
        .expect("fileId")
        .to_owned();
    client
        .patch(
            &format!("{TEST_WS}/courses/{course_id}/units/{unit_id}"),
            &json!({
                "readAt": read_at,
                "body": {
                    "type": "doc",
                    "content": [{
                        "type": "file",
                        "attrs": {"fileId": file_id},
                    }]
                }
            }),
        )
        .await
        .check_ok();
    (course_id, unit_id, file_id)
}

#[tokio::test]
async fn mcp_fsrs_tools_list_create_and_read_study_unit_links() {
    let th = Setup::native().start().await.init_basic().await;
    let (course_id, unit_id, file_id) = seed_course_unit_with_pdf(&th.client).await;

    let reader = agent_of(&th, &th.client, "read", &[TEST_WORKSPACE_ID]).await;
    let writer = agent_writing(&th, &th.client).await;

    // Read-only token cannot invoke create_review_card.
    let write_denied = refused(
        &reader,
        "create_review_card",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "cardKind": "qa",
            "front": "What is memoization?",
            "back": "Top-down caching",
        }),
    )
    .await;
    assert_eq!(write_denied["reason"], "token_scope_insufficient");

    // Write token creates one unit-anchored Cloze card and one file-anchored Q/A card.
    let created_unit_card = called(
        &writer,
        "create_review_card",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "cardKind": "cloze",
            "front": "DP needs {{c1::optimal substructure}} and overlapping subproblems.",
            "deckContainerId": course_id,
            "sourceKind": "unit",
            "sourceContainerId": course_id,
            "sourceTargetId": unit_id,
            "sourceSectionAnchor": "Bellman Equation",
        }),
    )
    .await;
    let unit_card_id = created_unit_card["card"]["id"]
        .as_str()
        .expect("unit card id")
        .to_owned();

    let created_file_card = called(
        &writer,
        "create_review_card",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "cardKind": "qa",
            "front": "Knapsack complexity?",
            "back": "$O(nW)$",
            "sourceKind": "file",
            "sourceContainerId": course_id,
            "sourceTargetId": file_id,
            "sourcePageNumber": 4,
        }),
    )
    .await;
    let file_card_id = created_file_card["card"]["id"]
        .as_str()
        .expect("file card id")
        .to_owned();

    // Read token lists due review cards and sees both with nextIntervals.
    let due = called(
        &reader,
        "list_due_review_cards",
        &json!({"workspaceId": TEST_WORKSPACE_ID}),
    )
    .await;
    assert_eq!(due["dueCount"], 2);
    assert_eq!(due["cards"].as_array().map(Vec::len), Some(2));
    assert!(due["cards"][0]["nextIntervals"]["good"]["intervalSeconds"].is_i64());

    // Read token reads study unit links -> finds attachment and both anchored review cards.
    let links = called(
        &reader,
        "get_study_unit_links",
        &json!({
            "workspaceId": TEST_WORKSPACE_ID,
            "courseId": course_id,
            "unitId": unit_id,
        }),
    )
    .await;
    assert_eq!(links["unit"]["title"], "Dynamic Programming");
    assert_eq!(links["attachments"][0]["fileId"], file_id);
    let card_ids: Vec<&str> = links["reviewCards"]
        .as_array()
        .expect("reviewCards array")
        .iter()
        .filter_map(|c: &Value| c["id"].as_str())
        .collect();
    assert!(card_ids.contains(&unit_card_id.as_str()), "{card_ids:?}");
    assert!(card_ids.contains(&file_card_id.as_str()), "{card_ids:?}");

    th.teardown().await;
}
