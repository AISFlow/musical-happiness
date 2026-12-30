//! Filing a board in a category: a path that names a workspace takes no board of
//! another, hides none of one, takes a template, and the database itself refuses a
//! board of another workspace.

use fvoci_model::{Container, ContainerMember, ContainerVisibility, new_id};
use reqwest::StatusCode;
use serde_json::json;

use super::super::answer;
use super::super::common::{
    HIDDEN_WORKSPACE_ID, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, UNKNOWN_ID,
};
use super::sidebar;

#[tokio::test]
async fn a_category_path_rejects_a_normal_board_from_another_workspace() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let categories = sidebar(&ts.client, ROOT_WS).await;
    let category = &categories[0].category;
    let hidden = ts
        .client
        .put(
            &format!(
                "{ROOT_WS}/categories/{}/containers/{}",
                category.id, board.id
            ),
            &json!({}),
        )
        .await;
    let absent = ts
        .client
        .put(
            &format!(
                "{ROOT_WS}/categories/{}/containers/{UNKNOWN_ID}",
                category.id
            ),
            &json!({}),
        )
        .await;
    let after = sidebar(&ts.client, ROOT_WS).await;
    let filed = after
        .iter()
        .flat_map(|entry| &entry.container_metadata)
        .any(|metadata| metadata.container_id == board.id);
    ts.teardown().await;
    assert_eq!(
        (answer(&hidden), filed),
        (answer(&absent), false),
        "a board of another workspace must not be filed through this workspace's path"
    );
}

/// Hiding and showing a board through a category compare the workspaces as filing
/// does: a board of another workspace the user works in answers as one that is not
/// there. A built-in template, the system organization's, is in no workspace of the
/// user's and is filed, hidden and shown in any.
#[tokio::test]
async fn a_category_path_hides_no_board_of_another_workspace_but_takes_a_template() {
    let ts = Setup::native().start().await.init_basic().await;
    ts.app
        .init_templates()
        .await
        .expect("the built-in templates are installed");
    let template = ts
        .app
        .store()
        .get_builtin_templates()
        .await
        .expect("the built-in templates")
        .remove(0);
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let categories = sidebar(&ts.client, ROOT_WS).await;
    let category = format!(
        "{ROOT_WS}/categories/{}/containers",
        categories[0].category.id
    );
    let mut answers = Vec::new();
    for (change, hidden) in [("hide", true), ("unhide", false)] {
        let change_to = json!({ "hidden": hidden });
        let hidden = ts
            .client
            .put(&format!("{category}/{}", board.id), &change_to)
            .await;
        let absent = ts
            .client
            .put(&format!("{category}/{UNKNOWN_ID}"), &change_to)
            .await;
        answers.push((change, answer(&hidden) == answer(&absent), absent.status));
    }
    let filed = ts
        .client
        .put(&format!("{category}/{}", template.id), &json!({}))
        .await
        .status;
    let hidden = ts
        .client
        .put(
            &format!("{category}/{}", template.id),
            &json!({ "hidden": true }),
        )
        .await
        .status;
    let after = sidebar(&ts.client, ROOT_WS).await;
    let template_hidden = after
        .iter()
        .flat_map(|entry| &entry.container_metadata)
        .find(|metadata| metadata.container_id == template.id)
        .map(|metadata| metadata.hidden);
    ts.teardown().await;
    assert_eq!(
        answers,
        [
            ("hide", true, StatusCode::NOT_FOUND),
            ("unhide", true, StatusCode::NOT_FOUND),
        ],
        "a board of another workspace answers as one that is not there"
    );
    assert_eq!(
        (filed, hidden, template_hidden),
        (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT, Some(true)),
        "a built-in template is filed and hidden in the workspace's category"
    );
}

/// A board of a workspace the user is not in, where the user is still on the board,
/// is not there for them: a board role opens nothing outside the workspace. Through a
/// category of their own workspace it is not filed either, and answers as a board that
/// is not there.
#[tokio::test]
async fn a_category_path_rejects_a_board_the_user_is_on_in_a_workspace_they_are_not_in() {
    let ts = Setup::native().start().await.init_basic().await;
    let user_id = ts.client.me().await.id;
    let mut board = Container {
        id: new_id(),
        workspace_id: HIDDEN_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Private,
        ..Container::default()
    };
    // Stored past the rule that only who works in a workspace is made the admin of a
    // board there: the state is what the route must not be led astray by.
    ts.app
        .store()
        .insert_container(&mut board, &user_id)
        .await
        .expect("a board of a workspace the user is not in");
    ts.app
        .store()
        .save_member(&ContainerMember {
            container_id: board.id.clone(),
            user_id: user_id.clone(),
            role: fvoci_model::ContainerRole::Admin,
            synthetic: false,
            inherited_role: None,
        })
        .await
        .expect("the user is on a board of a workspace they are not in");
    let categories = sidebar(&ts.client, ROOT_WS).await;
    let category = format!(
        "{ROOT_WS}/categories/{}/containers",
        categories[0].category.id
    );
    let seen = ts
        .client
        .get(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .status;
    let filed = ts
        .client
        .put(&format!("{category}/{}", board.id), &json!({}))
        .await;
    let absent = ts
        .client
        .put(&format!("{category}/{UNKNOWN_ID}"), &json!({}))
        .await;
    ts.teardown().await;
    assert_eq!(
        seen,
        StatusCode::NOT_FOUND,
        "a board role outside the workspace opens nothing"
    );
    assert_eq!(
        answer(&filed),
        answer(&absent),
        "a board of a workspace the user is not in answers as one that is not there"
    );
}

/// PostgreSQL refuses filing another workspace's board in a category
/// (`category_containers_container_of_its_organization`), while a local board moves to
/// its default category when deleted.
#[tokio::test]
async fn postgres_rejects_filing_a_board_of_another_workspace_in_a_category() {
    let ts = Setup::native().start().await.init_basic().await;
    let user_id = ts.client.me().await.id;
    let ours = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let theirs = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let category = ts
        .app
        .create_category(fvoci_model::Category {
            name: "Local".to_owned(),
            user_id: user_id.clone(),
            workspace_id: ROOT_WORKSPACE_ID.to_owned(),
            ..fvoci_model::Category::default()
        })
        .await
        .expect("category");
    let store = ts.app.store();
    let both = [ours.id.clone(), theirs.id.clone()];
    let rejected = store
        .add_update_category_container(&user_id, &category.id, &both)
        .await;
    assert!(
        rejected.is_err_and(|e| e.is_not_found()),
        "cross-workspace filing rejected"
    );
    store
        .add_update_category_container(&user_id, &category.id, std::slice::from_ref(&ours.id))
        .await
        .expect("same-workspace filing");
    let deleted = ts
        .client
        .delete(&format!("{ROOT_WS}/categories/{}", category.id))
        .await
        .status;
    let boards: Vec<String> = sidebar(&ts.client, &format!("/w/{ROOT_WORKSPACE_ID}"))
        .await
        .into_iter()
        .flat_map(|e| e.container_metadata)
        .map(|m| m.container_id)
        .collect();
    ts.teardown().await;
    assert_eq!(deleted, StatusCode::NO_CONTENT);
    assert!(boards.contains(&ours.id) && !boards.contains(&theirs.id));
}
