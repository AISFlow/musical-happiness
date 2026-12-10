//! The search of what cards say (`searchWorkspaceContent`): the helpers of the search
//! tests, and the parameters, which are checked before anything is asked.

use fvoci_model::{Block, BlockType, Card, Container, ContainerVisibility, SearchHit, new_id};
use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::boards::new_board;
use crate::common::{
    ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};

/// The settings of a server whose users search as often as they like: the limit has a
/// test of its own.
pub(crate) fn unlimited() -> SearchSettings {
    SearchSettings {
        search_requests_per_second: 0,
        ..SearchSettings::default()
    }
}

/// A server whose users search as often as they like, with its two users.
pub(crate) async fn started() -> TestServer {
    Setup::native()
        .search(unlimited())
        .start()
        .await
        .init_basic()
        .await
}

fn body(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

/// A card made through the API, with a body of one paragraph.
pub(crate) async fn new_card(client: &Client, board_id: &str, title: &str, text: &str) -> Card {
    client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": title, "body": body(text)}),
        )
        .await
        .created_json()
}

/// A card stored past the API, on behalf of nobody, on any board.
pub(crate) async fn stored_card(store: &fvoci_store::Store, board_id: &str, title: &str) -> String {
    let mut block = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    };
    store
        .insert_block(&mut block, "")
        .await
        .expect("the card is stored");
    block.id
}

/// A value as a query writes it: everything but letters and digits percent-encoded.
fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The search of a workspace with these parameters.
pub(crate) async fn search_with(
    client: &Client,
    workspace: &str,
    parameters: &[(&str, &str)],
) -> ApiResponse {
    let query: Vec<String> = parameters
        .iter()
        .map(|(name, value)| format!("{name}={}", encoded(value)))
        .collect();
    client
        .get(&format!("{workspace}/search?{}", query.join("&")))
        .await
}

pub(crate) async fn search(client: &Client, workspace: &str, query: &str) -> ApiResponse {
    search_with(client, workspace, &[("q", query)]).await
}

/// The identifiers a search found, sorted.
pub(crate) fn found(response: &ApiResponse) -> Vec<String> {
    let hits: Vec<SearchHit> = response.ok_json();
    let mut ids: Vec<String> = hits.into_iter().map(|hit| hit.id).collect();
    ids.sort();
    ids
}

pub(crate) fn sorted(ids: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn the_database_is_searched_and_a_workspace_of_another_is_not_there() {
    let th = Setup::native().start().await.init_basic().await;
    let board: Container = th
        .client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Open,
            "Support",
        ))
        .await
        .created_json();
    let card = new_card(&th.client, &board.id, "고객 응대", "환불규정을 따른다").await;

    let config = th.anonymous().get("/client-config").await.value();
    let answer = search(&th.client, TEST_WS, "환불").await;
    let elsewhere = search(&th.client, &format!("/w/{UNKNOWN_ID}"), "환불").await;
    th.teardown().await;

    assert_eq!(config["searchEnabled"], true, "{config}");
    let hits: Vec<SearchHit> = answer.ok_json();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].id, card.id);
    // A workspace that is not the user's is not there, as for any other route.
    elsewhere.check_status(StatusCode::NOT_FOUND);
    assert_eq!(elsewhere.check_problem().get("reason"), None);
}

/// A private board of the test workspace with the user of `client` as its admin.
pub(crate) async fn private_board(client: &Client, title: &str) -> Container {
    client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            title,
        ))
        .await
        .created_json()
}

/// Makes a user that of a role in the test workspace.
pub(crate) async fn set_role(th: &TestServer, user_id: &str, role: &str) {
    th.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = '{role}' WHERE user_id = '{user_id}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("the user's role in the test workspace is set");
}

#[tokio::test]
async fn what_a_search_asks_for_is_checked_before_anything_is_asked() {
    let th = started().await;
    let get = |parameters: &'static [(&'static str, &'static str)]| {
        search_with(&th.client, TEST_WS, parameters)
    };

    let too_long = "가".repeat(201);
    let long = search(&th.client, TEST_WS, &too_long).await;
    let longest = search(&th.client, TEST_WS, &"가".repeat(200)).await;
    let kind = get(&[("q", "x"), ("kind", "comment")]).await;
    let card = get(&[("q", "x"), ("kind", "card")]).await;
    let limits = [
        get(&[("q", "x"), ("limit", "0")]).await,
        get(&[("q", "x"), ("limit", "51")]).await,
        get(&[("q", "x"), ("limit", "-1")]).await,
        get(&[("q", "x"), ("limit", "many")]).await,
    ];
    let most = get(&[("q", "x"), ("limit", "50")]).await;
    let anonymous = search(&th.anonymous(), TEST_WS, "x").await;
    let stranger = th.add_user("outsider").await;
    th.app
        .store()
        .remove_workspace_member(TEST_WORKSPACE_ID, &stranger.me().await.id, "")
        .await
        .expect("the user leaves the test workspace");
    let outside = search(&stranger, TEST_WS, "x").await;
    th.teardown().await;

    long.check_bad_request();
    assert_eq!(long.check_problem()["errors"][0]["parameter"], "q");
    longest.check_ok();
    kind.check_bad_request();
    assert_eq!(kind.check_problem()["errors"][0]["parameter"], "kind");
    card.check_ok();
    for limit in &limits {
        limit.check_bad_request();
        assert_eq!(limit.check_problem()["errors"][0]["parameter"], "limit");
    }
    most.check_ok();
    anonymous.check_unauthorized();
    outside.check_not_found();
}
