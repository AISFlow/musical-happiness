//! Integration and application-layer tests for sidebar categories and board filing:
//! category CRUD, ordering, default category creation, validation, and cross-user isolation.
//!
//! All tests run against a real store.

use fvoci_model::{
    Category, CategoryContainerMetadata, CategoryContainers, CategoryType, Container,
    ContainerVisibility, User, WorkspaceEntry, is_id, new_id,
};
use fvoci_server::error::AppError;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TestServer,
    UNKNOWN_ID,
};

mod isolation;
mod routes;

/// What a write answers that was given text where it needs an identifier.
pub(crate) const NOT_AN_IDENTIFIER: &str = "an identifier in the request is not a valid identifier";

pub(crate) fn category(workspace_id: &str, user_id: &str, name: &str) -> Category {
    Category {
        name: name.to_owned(),
        user_id: user_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        ..Category::default()
    }
}

/// Puts a board into the store without going through the board routes: of `admin`, or of the
/// harness's stranger, who is no member of it.
async fn stored_board(
    th: &TestServer,
    workspace_id: &str,
    visibility: ContainerVisibility,
    admin: Option<&str>,
) -> Container {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility,
        ..Container::default()
    };
    let store = th.app.store();
    let stored = if let Some(admin) = admin {
        let stored = store.insert_container_with_admin(&mut board, admin).await;
        stored.map(drop)
    } else {
        let stranger = th.stranger().await;
        store.insert_container(&mut board, &stranger).await
    };
    stored.expect("the board is inserted");
    board
}

/// Puts an open board into the store with `user_id` as its administrator.
async fn board_with_admin(th: &TestServer, workspace_id: &str, user_id: &str) -> Container {
    stored_board(th, workspace_id, ContainerVisibility::Open, Some(user_id)).await
}

/// Puts an open board into the store, of which nobody is a member, and returns its
/// identifier: every user of the workspace sees it, and it is filed nowhere by itself.
pub(crate) async fn open_board(th: &TestServer, workspace_id: &str) -> String {
    let board = stored_board(th, workspace_id, ContainerVisibility::Open, None);
    board.await.id
}

/// Puts `count` open boards into the store, as [`open_board`] does.
pub(crate) async fn open_boards(th: &TestServer, workspace_id: &str, count: usize) -> Vec<String> {
    let mut boards = Vec::with_capacity(count);
    for _ in 0..count {
        boards.push(open_board(th, workspace_id).await);
    }
    boards
}

/// Puts a private board into the store that the test's users are no members of, and
/// returns its identifier.
async fn board_of_somebody_else(th: &TestServer, workspace_id: &str) -> String {
    let board = stored_board(th, workspace_id, ContainerVisibility::Private, None);
    board.await.id
}

fn categories_path(workspace_id: &str) -> String {
    format!("/w/{workspace_id}/categories")
}

/// The user's sidebar in the workspace, as they enter it (`getWorkspaceEntry`).
pub(crate) async fn category_boards(
    client: &Client,
    workspace_id: &str,
) -> Vec<CategoryContainers> {
    let entry = format!("/w/{workspace_id}/entry");
    let entry: WorkspaceEntry = client.get(&entry).await.ok_json();
    entry.categories
}

/// `CreateCategory`
pub(crate) async fn create_category(client: &Client, category: &Category) -> Category {
    let categories = categories_path(&category.workspace_id);
    client.post(&categories, category).await.created_json()
}

/// Files a board under a category (`putCategoryContainer`).
pub(crate) async fn file_board(
    client: &Client,
    workspace_id: &str,
    category_id: &str,
    board_id: &str,
) {
    let place = format!("/w/{workspace_id}/categories/{category_id}/containers/{board_id}");
    client.put(&place, &json!({})).await.check_no_content();
}

fn names(category_boards: &[CategoryContainers]) -> Vec<&str> {
    let entries = category_boards.iter();
    entries.map(|entry| entry.category.name.as_str()).collect()
}

pub(crate) fn ids(category_boards: &[CategoryContainers]) -> Vec<&str> {
    let entries = category_boards.iter();
    entries.map(|entry| entry.category.id.as_str()).collect()
}

pub(crate) fn board_ids(entry: &CategoryContainers) -> Vec<&str> {
    let boards = entry.container_metadata.iter();
    boards
        .map(|metadata| metadata.container_id.as_str())
        .collect()
}

/// The name of each category with the boards in it, sorted, of which none is hidden.
#[track_caller]
fn filed(listed: &[CategoryContainers]) -> Vec<(&str, Vec<&str>)> {
    let each = listed.iter().map(|entry| {
        let mut boards = entry.container_metadata.iter();
        let hidden = boards.any(|metadata| metadata.hidden);
        assert!(!hidden, "a hidden board: {entry:?}");
        let mut boards = board_ids(entry);
        boards.sort_unstable();
        (entry.category.name.as_str(), boards)
    });
    each.collect()
}

/// The boards as [`filed`] tells them.
fn sorted(boards: &[String]) -> Vec<&str> {
    let mut boards: Vec<&str> = boards.iter().map(String::as_str).collect();
    boards.sort_unstable();
    boards
}

/// The one entry with the given category identifier.
#[track_caller]
pub(crate) fn entry<'a>(
    category_boards: &'a [CategoryContainers],
    category_id: &str,
) -> &'a CategoryContainers {
    let mut entries = category_boards.iter();
    let entry = entries.find(|entry| entry.category.id == category_id);
    entry.unwrap_or_else(|| panic!("category {category_id} is listed"))
}

#[track_caller]
pub(crate) fn check_error(response: &ApiResponse, status: StatusCode, message: &str) {
    response.check_error(status, message);
}

// ---------------------------------------------------------------------------------------
// Sidebar HTTP route workflows

/// Two boards that `board` makes for the user of `th`: the first is filed under the default
/// category, the second is moved to a new one, on top, and back when that is deleted.
async fn walk(th: &TestServer, board: impl AsyncFn() -> String) {
    let user_id = th.client.me().await.id;
    let list = async || category_boards(&th.client, TEST_WORKSPACE_ID).await;
    let first = board().await;
    let listed = list().await;
    let alone = [("Boards", vec![first.as_str()])];
    assert_eq!(filed(&listed), alone, "the default category");
    let is = listed[0].category.category_type;
    assert_eq!(is, CategoryType::System, "a system category");

    let second = board().await;
    let made = category(TEST_WORKSPACE_ID, &user_id, "Category 2");
    let made = create_category(&th.client, &made).await;
    file_board(&th.client, TEST_WORKSPACE_ID, &made.id, &second).await;
    let two = [
        ("Category 2", vec![second.as_str()]),
        ("Boards", vec![first.as_str()]),
    ];
    assert_eq!(filed(&list().await), two, "the second is moved");

    let at = format!("{}/{}", categories_path(TEST_WORKSPACE_ID), made.id);
    th.client.delete(&at).await.check_no_content();
    let both = [first, second];
    let both = [("Boards", sorted(&both))];
    assert_eq!(filed(&list().await), both, "both are in the default one");
}

/// End-to-end sidebar workflow: creating categories, filing boards, and deleting. Creates
/// its boards through the board routes, which file a new board under the creator's default
/// category.
#[tokio::test]
async fn sidebar() {
    let th = Setup::one_user().start().await;
    let open = ContainerVisibility::Open;
    let board = async || th.create_board(TEST_WORKSPACE_ID, open).await.id;
    walk(&th, board).await;
    th.teardown().await;
}

/// Sidebar workflow with boards inserted directly into the store: the first is filed when
/// the default category is created, and the second is filed explicitly.
#[tokio::test]
async fn sidebar_with_boards_from_the_store() {
    let th = Setup::one_user().start().await;
    let user_id = th.client.me().await.id;
    let board = async || board_with_admin(&th, TEST_WORKSPACE_ID, &user_id).await.id;
    walk(&th, board).await;
    th.teardown().await;
}

/// Hiding and unhiding a board in a sidebar category. The board comes from the store and is
/// filed under the default category when that is created. Hiding a hidden board and showing
/// a visible one have no effect.
#[tokio::test]
async fn hide_unhide_container() {
    let th = Setup::one_user().start().await;
    let user_id = th.client.me().await.id;
    let board = board_with_admin(&th, TEST_WORKSPACE_ID, &user_id).await.id;
    let listed = category_boards(&th.client, TEST_WORKSPACE_ID).await;
    assert_eq!(filed(&listed), [("Boards", vec![board.as_str()])]);
    let categories = categories_path(TEST_WORKSPACE_ID);
    let place = format!("{categories}/{}/containers/{board}", listed[0].category.id);
    for hidden in [true, true, false, false] {
        let put = th.client.put(&place, &json!({"hidden": hidden})).await;
        put.check_no_content();
        let listed = category_boards(&th.client, TEST_WORKSPACE_ID).await;
        let container_id = board.clone();
        let is = CategoryContainerMetadata {
            container_id,
            hidden,
        };
        assert_eq!(listed[0].container_metadata, [is]);
    }
    th.teardown().await;
}

// ---------------------------------------------------------------------------------------
// Application-layer category tests

/// A server, a member of [`TEST_WORKSPACE_ID`] who never signs in, and what the application
/// does with the categories the member has there.
struct Shelf {
    th: TestServer,
    user_id: String,
}

impl Shelf {
    async fn start() -> Self {
        let th = Setup::native().start().await;
        let mut user = User {
            id: new_id(),
            username: "category-owner".to_owned(),
            email: "category-owner@sample.com".to_owned(),
            ..User::default()
        };
        let stored = th.app.store().create_user(&mut user).await;
        stored.expect("the user is stored");
        th.let_into_the_second_workspace(&user.id).await;
        let user_id = user.id;
        Self { th, user_id }
    }

    async fn make(&self, name: &str) -> Category {
        let made = category(TEST_WORKSPACE_ID, &self.user_id, name);
        let made = self.th.app.create_category(made).await;
        made.expect("a valid category is created")
    }

    async fn list(&self) -> Vec<CategoryContainers> {
        let app = &self.th.app;
        let listed = app.user_category_containers(&self.user_id, TEST_WORKSPACE_ID);
        listed.await.expect("the categories are listed")
    }

    /// The categories the store has, which reading does not make.
    async fn stored(&self) -> Vec<Category> {
        let store = self.th.app.store();
        let stored = store.get_user_categories(&self.user_id, TEST_WORKSPACE_ID);
        stored.await.expect("the categories are read")
    }

    /// The default category, created by listing the categories.
    async fn default_category(&self) -> Category {
        let listed = self.list().await.into_iter().map(|entry| entry.category);
        let mut system = listed.filter(|one| one.category_type == CategoryType::System);
        system.next().expect("the default category exists")
    }

    async fn delete(&self, category_id: &str) -> Result<Category, AppError> {
        let app = &self.th.app;
        app.delete_category(category_id, &self.user_id, TEST_WORKSPACE_ID)
            .await
    }

    async fn own_board(&self) -> String {
        board_with_admin(&self.th, TEST_WORKSPACE_ID, &self.user_id)
            .await
            .id
    }

    async fn order(&self, categories: &[&String]) -> Result<Vec<String>, AppError> {
        let order = categories.iter().map(|&id| id.clone()).collect();
        let app = &self.th.app;
        app.reorder_categories(&self.user_id, TEST_WORKSPACE_ID, order)
            .await
    }

    async fn order_boards(
        &self,
        category: &Category,
        boards: &[&String],
    ) -> Result<Vec<String>, AppError> {
        let order = boards.iter().map(|&id| id.clone()).collect();
        let (app, user_id) = (&self.th.app, &self.user_id);
        app.reorder_category_containers(user_id, TEST_WORKSPACE_ID, &category.id, order)
            .await
    }

    /// Three categories, the default one and two custom ones, in the order they are listed.
    async fn three_categories(&self) -> [String; 3] {
        self.default_category().await;
        self.make("Category 2").await;
        self.make("Category 3").await;
        let listed = self.list().await;
        let new_on_top = ["Category 3", "Category 2", "Boards"];
        assert_eq!(names(&listed), new_on_top, "new categories go on top");
        [0, 1, 2].map(|at| listed[at].category.id.clone())
    }

    /// A category with `count` boards filed in it, and those in the order they are listed.
    async fn category_with_boards(&self, count: usize) -> (Category, Vec<String>) {
        let created = self.make("Category 1").await;
        let boards = open_boards(&self.th, TEST_WORKSPACE_ID, count).await;
        self.file(&created, &boards).await;
        let boards: Vec<&String> = boards.iter().collect();
        let order = self.order_boards(&created, &boards);
        let order = order.await.expect("the boards are put in order");
        (created, order)
    }

    async fn file(&self, category: &Category, boards: &[String]) {
        let (app, user_id) = (&self.th.app, &self.user_id);
        let filed = app.add_update_user_category_container(
            TEST_WORKSPACE_ID,
            user_id,
            &category.id,
            boards,
        );
        filed.await.expect("the boards are filed");
    }
}

/// Creating a custom category persists it with the expected defaults.
#[tokio::test]
async fn create_category_base_case() {
    let on = Shelf::start().await;
    let created = on.make("Category").await;
    assert!(is_id(&created.id), "it got an identifier: {}", created.id);
    assert_eq!(created.name, "Category");
    assert_eq!(created.category_type, CategoryType::Custom);
    assert!(created.created_at > 0, "it got a creation time");
    assert_eq!(created.updated_at, created.created_at);
    let stored = on.th.app.category(&created.id).await.expect("it is stored");
    assert_eq!(stored, created, "what is returned is what is stored");
    on.th.teardown().await;
}

/// Rejects invalid category payloads at the application layer.
///
/// Unknown category types are prevented by the `CategoryType` enum and checked over HTTP
/// in `create_category_refuses_invalid_requests`.
#[tokio::test]
async fn create_category_creating_invalid_category() {
    let on = Shelf::start().await;
    let user_id = on.user_id.as_str();
    for (workspace_id, user_id, name, message) in [
        (TEST_WORKSPACE_ID, user_id, "", "the category has no name"),
        (TEST_WORKSPACE_ID, "", "Name", "the category names no user"),
        ("", user_id, "Name", "the category names no workspace"),
    ] {
        let invalid = category(workspace_id, user_id, name);
        let refused = on.th.app.create_category(invalid).await;
        let error = refused.expect_err("an invalid category is refused");
        assert_eq!(error.status(), StatusCode::BAD_REQUEST, "{error}");
        assert_eq!(error.to_string(), message, "the reason");
    }
    assert_eq!(on.stored().await, [], "nothing was stored");
    on.th.teardown().await;
}

/// The answer that creates the default category of a user who has other categories is
/// the same as the next one: the categories in their order, with their `sortOrder` as
/// stored. (It was off once: the new category last, the others not yet moved.)
#[tokio::test]
async fn the_answer_that_creates_the_default_category_is_the_next_one() {
    let on = Shelf::start().await;
    on.make("first").await;
    on.make("second").await;
    let creating = on.list().await;
    assert_eq!(creating, on.list().await);
    assert_eq!(creating.len(), 3, "{creating:?}");
    on.th.teardown().await;
}

/// Deleting a custom category succeeds and returns it.
#[tokio::test]
async fn delete_category_base_case() {
    let on = Shelf::start().await;
    let system = on.default_category().await;
    let created = on.make("Category 1").await;
    let deleted = on.delete(&created.id).await.expect("the owner deletes it");
    assert_eq!(deleted.id, created.id, "the deleted category is returned");
    assert!(deleted.deleted_at.is_some_and(|at| at > 0), "{deleted:?}");
    let left = on.list().await;
    assert_eq!(ids(&left), [system.id], "only the default is left");
    on.th.teardown().await;
}

/// Deleting an already-deleted category returns not found: there is nothing to delete a
/// second time, and the answer does not give the category again.
#[tokio::test]
async fn delete_category_trying_to_delete_already_deleted_category() {
    let on = Shelf::start().await;
    let created = on.make("Category 1").await;
    let deleted = on.delete(&created.id).await.expect("the owner deletes it");
    assert!(deleted.deleted_at.is_some_and(|at| at > 0), "{deleted:?}");
    for gone in [
        on.delete(&created.id).await,
        on.th.app.category(&created.id).await,
    ] {
        let error = gone.expect_err("there is no such category any more");
        assert_eq!(error.status(), StatusCode::NOT_FOUND, "{error}");
    }
    on.th.teardown().await;
}

/// Deleting a system category is refused.
#[tokio::test]
async fn delete_category_trying_to_delete_system_category() {
    let on = Shelf::start().await;
    let system = on.default_category().await;
    let error = on.delete(&system.id).await.expect_err("it stays");
    assert_eq!(error.status(), StatusCode::FORBIDDEN, "{error}");
    assert_eq!(error.to_string(), "a system category cannot be deleted");
    let stored = on.th.app.category(&system.id).await.expect("it is stored");
    assert_eq!(stored.deleted_at, None, "the category is not deleted");
    on.th.teardown().await;
}

/// Deleting a custom category moves its boards into the existing default category.
///
/// The helper is private; deleting a category exercises it.
#[tokio::test]
async fn move_containers_to_default_category_when_default_category_already_exists() {
    let on = Shelf::start().await;
    let system = on.default_category().await;
    let custom = on.make("Custom Category 1").await;
    let boards = open_boards(&on.th, TEST_WORKSPACE_ID, 2).await;
    on.file(&custom, &boards).await;
    let deleted = on.delete(&custom.id).await;
    deleted.expect("the category is deleted");
    let listed = on.list().await;
    assert_eq!(ids(&listed), [system.id], "only the default is left");
    assert_eq!(filed(&listed), [("Boards", sorted(&boards))]);
    on.th.teardown().await;
}

/// Deleting a custom category creates the default category when absent and moves boards into it.
#[tokio::test]
async fn move_containers_to_default_category_when_default_category_doesnt_already_exists() {
    let on = Shelf::start().await;
    // Created without listing the categories first, so there is no default one yet. The
    // board is filed through the store for the same reason.
    let custom = on.make("Custom Category 1").await;
    let boards = [open_board(&on.th, TEST_WORKSPACE_ID).await];
    let store = on.th.app.store();
    let filing = store.add_update_category_container(&on.user_id, &custom.id, &boards);
    filing.await.expect("the board is filed");
    assert_eq!(on.stored().await.len(), 1, "only the custom category");
    let deleted = on.delete(&custom.id).await;
    deleted.expect("the category is deleted");
    let listed = on.list().await;
    assert_eq!(filed(&listed), [("Boards", sorted(&boards))]);
    assert_eq!(listed[0].category.category_type, CategoryType::System);
    on.th.teardown().await;
}

/// Reordering categories persists the requested order.
#[tokio::test]
async fn reorder_categories_base_case() {
    let on = Shelf::start().await;
    let [first, second, third] = &on.three_categories().await;
    let new_order = [third, first, second];
    let answered = on.order(&new_order).await;
    let answered = answered.expect("an order that names every category is accepted");
    assert_eq!(answered.iter().collect::<Vec<_>>(), new_order);
    assert_eq!(ids(&on.list().await), new_order, "and is the listed order");
    on.th.teardown().await;
}

/// Reordering categories fails when not all existing categories are included.
#[tokio::test]
async fn reorder_categories_not_specifying_all_categories_should_fail() {
    let on = Shelf::start().await;
    let listed = on.three_categories().await;
    let refused = on.order(&[&listed[1], &listed[0]]).await;
    let error = refused.expect_err("an order that leaves a category out is refused");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(ids(&on.list().await), listed, "the order is unchanged");
    on.th.teardown().await;
}

/// The identifiers of the first user's default category in the first workspace and of two
/// more, made through the routes in this order.
async fn three_over_http(th: &TestServer) -> [String; 3] {
    let user_id = th.client.me().await.id;
    let default = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let make = async |name| {
        let made = category(ROOT_WORKSPACE_ID, &user_id, name);
        create_category(&th.client, &made).await.id
    };
    let (second, third) = (make("Category 2").await, make("Category 3").await);
    [default[0].category.id.clone(), second, third]
}

/// Category reorder verification succeeds when the new order matches all existing categories.
///
/// The verification helper is private; this goes through the route that calls it.
#[tokio::test]
async fn verify_new_categories_match_existing_base_case() {
    let th = Setup::native().start().await.init_basic().await;
    let [default, second, third] = three_over_http(&th).await;
    let new_order = [second, third, default];
    let order = format!("{ROOT_WS}/category-order");
    let answered = th.client.put(&order, &new_order).await;
    assert_eq!(answered.ok_json::<Vec<String>>(), new_order);
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), new_order, "and is the listed order");
    th.teardown().await;
}

/// Category reorder verification fails when category counts differ.
#[tokio::test]
async fn verify_new_categories_match_existing_different_category_counts() {
    let th = Setup::native().start().await.init_basic().await;
    let [_, second, third] = three_over_http(&th).await;
    let before = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let order = format!("{ROOT_WS}/category-order");
    let refused = th.client.put(&order, &[second, third]).await;
    let why = "the new order must list every category once: it has 2, the user has 3";
    check_error(&refused, StatusCode::BAD_REQUEST, why);
    let after = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&after), ids(&before), "the order is unchanged");
    th.teardown().await;
}

// ---------------------------------------------------------------------------------------
// Application-layer category-boards tests

/// Listing categories creates a default Boards category populated with existing boards.
#[tokio::test]
async fn get_user_category_containers_user_had_no_default_category_and_had_boards() {
    let th = Setup::native().start().await.init_basic().await;
    let user_id = th.client.me().await.id;
    let mut boards = Vec::new();
    for _ in 0..3 {
        boards.push(board_with_admin(&th, ROOT_WORKSPACE_ID, &user_id).await.id);
    }
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(filed(&listed), [("Boards", sorted(&boards))]);
    th.teardown().await;
}

/// Entering the workspace creates an empty default Boards category when the user has no
/// boards.
#[tokio::test]
async fn get_user_category_containers_user_had_no_default_category_but_had_no_boards() {
    let th = Setup::native().start().await.init_basic().await;
    let entered = th.client.get(&format!("{ROOT_WS}/entry")).await.value();
    let listed: Vec<CategoryContainers> =
        serde_json::from_value(entered["categories"].clone()).expect("the sidebar");
    assert_eq!(filed(&listed), [("Boards", vec![])]);
    let made = &listed[0].category;
    // The exact wire format of an entry.
    let entry = json!({
        "id": made.id,
        "name": "Boards",
        "userId": th.client.me().await.id,
        "workspaceId": ROOT_WORKSPACE_ID,
        "createdAt": made.created_at,
        "updatedAt": made.created_at,
        "type": "system",
        "containerMetadata": [],
        // Preserved quirk: a category created at the top is stored one place down.
        "sortOrder": 10,
    });
    assert_eq!(entered["categories"], json!([entry]));
    th.teardown().await;
}

/// Listing categories returns the existing default Boards category and its boards unchanged.
#[tokio::test]
async fn get_user_category_containers_user_already_had_a_default_boards_category_with_boards_in_it()
{
    let th = Setup::native().start().await.init_basic().await;
    let user_id = th.client.me().await.id;
    board_with_admin(&th, ROOT_WORKSPACE_ID, &user_id).await;
    board_with_admin(&th, ROOT_WORKSPACE_ID, &user_id).await;
    let first = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(first[0].container_metadata.len(), 2, "two boards");
    // A board that appears later is not filed by listing the categories.
    board_with_admin(&th, ROOT_WORKSPACE_ID, &user_id).await;
    let second = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(second, first, "the same category with the same boards");
    th.teardown().await;
}

/// Default Boards category initialization when the user has neither implicit nor explicit board access.
///
/// The helper is private; listing the categories of a user who has none calls it.
#[tokio::test]
async fn create_containers_category_user_doesnt_have_any_boards_implicit_or_explicit() {
    let on = Shelf::start().await;
    let listed = on.list().await;
    assert_eq!(filed(&listed), [("Boards", vec![])]);
    assert_eq!(listed[0].category.user_id, on.user_id, "of the user");
    assert_eq!(listed[0].category.workspace_id, TEST_WORKSPACE_ID);
    on.th.teardown().await;
}

/// Default Boards category initialization when the user has implicit access to an open
/// board without explicit membership: it is not filed.
#[tokio::test]
async fn create_containers_category_user_has_implicit_access_to_some_board() {
    let on = Shelf::start().await;
    open_boards(&on.th, TEST_WORKSPACE_ID, 3).await;
    assert_eq!(filed(&on.list().await), [("Boards", vec![])]);
    on.th.teardown().await;
}

/// Default Boards category initialization when the user has explicit board membership.
#[tokio::test]
async fn create_containers_category_user_has_explicit_access_to_some_board() {
    let on = Shelf::start().await;
    let (one, two, three) = (
        on.own_board().await,
        on.own_board().await,
        on.own_board().await,
    );
    let boards = [one, two, three];
    // A board of another workspace is not filed in this workspace's default category.
    board_with_admin(&on.th, ROOT_WORKSPACE_ID, &on.user_id).await;
    let listed = on.list().await;
    assert_eq!(filed(&listed), [("Boards", sorted(&boards))]);
    // What was returned at creation is what is stored.
    let again = on.list().await;
    assert_eq!(ids(&again), ids(&listed), "the same category");
    assert_eq!(filed(&again), filed(&listed), "the same boards");
    on.th.teardown().await;
}

/// Default Boards category initialization when the user has both implicit and explicit board
/// access: only the board the user is a member of is filed.
#[tokio::test]
async fn create_containers_category_user_has_both_implicit_and_explicit_access_to_some_board() {
    let on = Shelf::start().await;
    let own = on.own_board().await;
    open_boards(&on.th, TEST_WORKSPACE_ID, 2).await;
    assert_eq!(filed(&on.list().await), [("Boards", vec![own.as_str()])]);
    on.th.teardown().await;
}

/// Reordering boards within a category persists the new board order.
#[tokio::test]
async fn reorder_category_containers_base_case() {
    let on = Shelf::start().await;
    let (created, boards) = on.category_with_boards(2).await;
    assert_eq!(board_ids(entry(&on.list().await, &created.id)), boards);
    let reversed = [&boards[1], &boards[0]];
    let new_order = on.order_boards(&created, &reversed).await;
    let new_order = new_order.expect("an order that names every board is accepted");
    assert_eq!(new_order.iter().collect::<Vec<_>>(), reversed);
    let listed = on.list().await;
    assert_eq!(board_ids(entry(&listed, &created.id)), reversed);
    on.th.teardown().await;
}

/// Reordering boards within a category fails when not all boards in the category are listed.
#[tokio::test]
async fn reorder_category_containers_not_specifying_all_boards() {
    let on = Shelf::start().await;
    let (created, boards) = on.category_with_boards(3).await;
    let refused = on.order_boards(&created, &[&boards[1], &boards[0]]).await;
    let error = refused.expect_err("an order that leaves a board out is refused");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST, "{error}");
    let listed = on.list().await;
    assert_eq!(board_ids(entry(&listed, &created.id)), boards, "unchanged");
    on.th.teardown().await;
}
