//! Putting the properties of a card in order over the socket: the order is stored, and
//! the board is told.

use fvoci_model::{Container, ContainerVisibility, new_id};
use serde_json::{Value, json};

use super::{PATIENCE, Socket, subscribe_to_workspace};
use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};

/// A private board of the root workspace with the text properties `a`, `b` and `c`, in that
/// order, and `admin` as its admin.
async fn board_with_three_properties(th: &TestServer, admin: &str) -> Container {
    let property = |id: &str| {
        fvoci_model::CardPropertyDefinition::new(id, id, fvoci_model::PropertyType::Text)
    };
    let mut board = Container {
        id: new_id(),
        workspace_id: ROOT_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Private,
        card_properties: vec![property("a"), property("b"), property("c")],
        ..Container::default()
    };
    th.app
        .store()
        .insert_container_with_admin(&mut board, admin)
        .await
        .expect("the board is stored with the admin");
    board
}

/// The card properties of a board are put in a new order by naming all of them: the
/// answer is the order, the board has it, and the listeners hear `containerChanged`. An
/// order that leaves one out,
/// names one twice or names one the board does not have is 400 and changes nothing; a
/// commenter may not, nor a stranger.
#[tokio::test]
async fn card_properties_are_put_in_order_and_the_board_is_told() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let editor_client = th.add_user("editor").await;
    let editor = editor_client.me().await;
    let board = board_with_three_properties(&th, &user1.id).await;
    for (user, role) in [(&user2.id, "commenter"), (&editor.id, "editor")] {
        th.client
            .add_member_in(
                ROOT_WORKSPACE_ID,
                &fvoci_model::ContainerMember {
                    container_id: board.id.clone(),
                    user_id: user.clone(),
                    role: role.parse().expect("a valid role"),
                    synthetic: false,
                    inherited_role: None,
                },
            )
            .await
            .check_ok();
    }
    let path = format!("{ROOT_WS}/boards/{}/property-order", board.id);
    let ids = |board: &Value| -> Vec<Value> {
        board["cardProperties"]
            .as_array()
            .expect("properties")
            .iter()
            .map(|property| property["id"].clone())
            .collect()
    };
    let mut socket = Socket::connect_as(&th.client).await;
    subscribe_to_workspace(&th, &mut socket, ROOT_WORKSPACE_ID, &user1.id).await;

    let answered: Vec<String> = th.client.put(&path, &["c", "a", "b"]).await.ok_json();
    assert_eq!(answered, ["c", "a", "b"]);
    let message = socket
        .next_json(PATIENCE)
        .await
        .expect("the board's listeners are told");
    assert_eq!(message["type"], json!("containerChanged"), "{message}");
    assert_eq!(
        ids(&message["container"]),
        [json!("c"), json!("a"), json!("b")]
    );
    let stored = th
        .client
        .get(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .value();
    assert_eq!(ids(&stored), [json!("c"), json!("a"), json!("b")]);
    assert_eq!(stored["modifiedBy"], json!(user1.id), "{stored}");

    // An editor may, as with patchContainer; the board is marked as changed by them.
    let answered: Vec<String> = editor_client.put(&path, &["b", "c", "a"]).await.ok_json();
    assert_eq!(answered, ["b", "c", "a"]);
    let by_editor = th
        .client
        .get(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .value();
    assert_eq!(by_editor["modifiedBy"], json!(editor.id), "{by_editor}");
    assert!(
        by_editor["updatedAt"].as_i64() >= stored["updatedAt"].as_i64(),
        "{by_editor}"
    );
    socket.next_json(PATIENCE).await.expect("told again");

    for order in [
        json!(["c", "a"]),
        json!(["c", "a", "b", "b"]),
        json!(["c", "a", "b", "d"]),
        json!(["c", "a", "d"]),
        json!({"order": ["a"]}),
    ] {
        th.client.put(&path, &order).await.check_bad_request();
    }
    th.client2
        .put(&path, &["a", "b", "c"])
        .await
        .check_status(reqwest::StatusCode::FORBIDDEN);
    let stranger = th.add_user("stranger").await;
    stranger
        .put(&path, &["a", "b", "c"])
        .await
        .check_status(reqwest::StatusCode::NOT_FOUND);
    let stored = th
        .client
        .get(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .value();
    assert_eq!(
        ids(&stored),
        [json!("b"), json!("c"), json!("a")],
        "nothing refused changed it"
    );
}
