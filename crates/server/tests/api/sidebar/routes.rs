//! The category routes: what each takes and refuses, and the exact answers.

use super::*;
use crate::steps::Steps;
use fvoci_model::MAX_TIME_MILLIS;

/// What is told of a category that is not there for who asks.
const NO_CATEGORY: &str = r#"404 | /detail is "category not found""#;

/// What is told of a request that is a bad one and nothing more particular.
const BAD_REQUEST: &str = r#"400 | /type is "/problems/bad-request""#;

/// What is told of a method the path does not take.
const NOT_ALLOWED: &str = r#"405 | /detail is "method not allowed""#;

/// The steps of a server about the categories of `user_id`, its first user: `{mine}` is
/// the two members that say whose a category of the root workspace is.
fn steps_of(th: &TestServer, user_id: &str) -> Steps {
    let mut steps = Steps::of(th);
    let mine = format!(r#""userId": "{user_id}", "workspaceId": "{ROOT_WORKSPACE_ID}""#);
    steps.name("user", user_id);
    steps.name("mine", mine);
    steps
}

/// A category of the root workspace called `name`, made by the first user, `user_id`.
async fn made(th: &TestServer, user_id: &str, name: &str) -> Category {
    create_category(&th.client, &category(ROOT_WORKSPACE_ID, user_id, name)).await
}

/// The first category the first user has in the root workspace, which the listing makes.
async fn default_category(th: &TestServer) -> String {
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    listed[0].category.id.clone()
}

// ---------------------------------------------------------------------------------------
// Category route validation and exact HTTP responses

/// Each route of the categories refuses a request without a session token (401).
#[tokio::test]
async fn category_routes_need_a_session() {
    let th = Setup::native().start().await.init_basic().await;
    let anonymous = th.anonymous();
    let requests = [
        (Method::POST, "categories"),
        (Method::PUT, "category-order"),
        (Method::PATCH, "categories/any"),
        (Method::DELETE, "categories/any"),
        (Method::PUT, "categories/any/container-order"),
        (Method::PUT, "categories/any/containers/any"),
    ];

    for (method, path) in requests {
        let path = format!("{ROOT_WS}/{path}");
        let response = anonymous.send_raw_body(method, &path, "{}").await;
        check_error(&response, StatusCode::UNAUTHORIZED, "no session token");
    }

    th.teardown().await;
}

/// The category routes are about a workspace that exists. A path that names no workspace answers
/// that, whatever else it names, and alike for an identifier of nothing and for text
/// that is no identifier. (While the server had one workspace and took any name for it, these
/// requests were answered for their category.)
#[tokio::test]
async fn category_routes_need_a_workspace_that_exists() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let created = made(&th, &user.id, "Cat A").await;
    let board = board_with_admin(&th, ROOT_WORKSPACE_ID, &user.id).await;
    file_board(&th.client, ROOT_WORKSPACE_ID, &created.id, &board.id).await;
    let before = category_boards(&th.client, ROOT_WORKSPACE_ID).await;

    for workspace_id in [UNKNOWN_ID, "1"] {
        let categories = categories_path(workspace_id);
        let one = format!("{categories}/{}", created.id);
        let place = format!("{one}/containers/{}", board.id);
        let order = format!("{one}/container-order");
        let new = json!({"name": "New", "userId": user.id, "workspaceId": workspace_id});
        let all = format!("/w/{workspace_id}/category-order");
        let requests = [
            (Method::POST, categories.clone(), new),
            (Method::PUT, all, json!(ids(&before))),
            (Method::PATCH, one.clone(), json!({"name": "Renamed"})),
            (Method::DELETE, one.clone(), Value::Null),
            (Method::PUT, order, json!([board.id])),
            (Method::PUT, place, json!({"hidden": true})),
        ];
        for (method, path, body) in requests {
            let body = body.to_string();
            let response = th.client.send_raw_body(method, &path, &body).await;
            check_error(&response, StatusCode::NOT_FOUND, "workspace not found");
        }
    }

    let after = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(after, before, "none of these changed anything");

    th.teardown().await;
}

/// The default category is created by the first listing, once per workspace, and is the same
/// from then on.
#[tokio::test]
async fn the_default_category_is_created_once_per_workspace() {
    let th = Setup::native().start().await.init_basic().await;

    let first = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let second = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let elsewhere = category_boards(&th.client, TEST_WORKSPACE_ID).await;
    let other_user = category_boards(&th.client2, ROOT_WORKSPACE_ID).await;

    assert_eq!(names(&first), ["Boards"], "created by the first listing");
    assert_eq!(second, first, "and not again by the second");
    assert_eq!(names(&elsewhere), ["Boards"], "each workspace has its own");
    assert_ne!(ids(&elsewhere), ids(&first), "with its own identifier");
    let place = &elsewhere[0].category.workspace_id;
    assert_eq!(place, TEST_WORKSPACE_ID, "in that workspace");
    assert_eq!(names(&other_user), ["Boards"], "each user has their own");
    assert_ne!(ids(&other_user), ids(&first), "with its own identifier");

    th.teardown().await;
}

/// The default category is recognised by `CategoryType::System`, so a custom category
/// named "Boards" does not suppress creating the system default category.
#[tokio::test]
async fn a_custom_category_named_boards_stands_in_for_the_default_one() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let custom = made(&th, &user.id, "Boards").await;

    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;

    assert_eq!(listed.len(), 2, "custom and system default coexist");
    assert_eq!(listed[0].category.id, custom.id);
    assert_eq!(listed[0].category.category_type, CategoryType::Custom);
    assert_eq!(listed[1].category.category_type, CategoryType::System);

    th.teardown().await;
}

/// What creating a category answers, member by member.
#[tokio::test]
async fn create_category_answers_the_stored_category() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let mut steps = steps_of(&th, &user.id);

    let made = r#"POST {root}/categories {"name": "Cat A", {mine}} => 201"#;
    let response = steps.run(made).await;
    let created: Category = response.json();
    let stored = json!({
        "id": created.id, "name": "Cat A", "userId": user.id, "workspaceId": ROOT_WORKSPACE_ID,
        "createdAt": created.created_at, "updatedAt": created.created_at,
        // Preserved quirk: a category created at the top is stored one place down.
        "sortOrder": 10, "type": "custom",
    });
    assert_eq!(response.value(), stored, "the created category");
    assert!(is_id(&created.id), "a generated identifier: {}", created.id);
    assert!(created.created_at > 0, "a creation time");

    // What the client may choose: the times and the type. A
    // negative sort order counts as zero and a `sorting` member is no member of a
    // category. The identifier is the server's to make.
    let chosen = r#"POST {root}/categories {"name": "With id", {mine}, "sortOrder": -5,
    "createdAt": 5, "sorting": "alpha", "type": "system"} => 201"#;
    let answered: Value = steps.run(chosen).await.json();
    let made_id = answered["id"].as_str().expect("an identifier").to_owned();
    assert!(is_id(&made_id), "a generated identifier: {made_id}");
    let stored = json!({
        "id": made_id, "name": "With id", "userId": user.id, "workspaceId": ROOT_WORKSPACE_ID,
        "createdAt": 5, "updatedAt": 5, "sortOrder": 10, "type": "system",
    });
    assert_eq!(answered, stored, "the created category");

    // A blank type is no type, and not the default; `null` is none (`request_forms`).
    let blank = r#"POST {root}/categories {"name": "Blank type", {mine}, "type": "{blank}"}
    => 400 | at /type"#;
    steps.each("blank", &["  ", ""], blank).await;

    th.teardown().await;
}

/// A new category's times and place are the client's to choose within what the store
/// keeps whole: a time from the epoch to `MAX_TIME_MILLIS` (`i64::MAX` would be stored as
/// `infinity` on PostgreSQL), and a place that moving every category down by 10 does not
/// overflow. Nothing of a refused one is stored, and one made at the ends still moves.
#[tokio::test]
async fn create_category_refuses_times_and_places_past_what_is_kept() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let path = &format!("{ROOT_WS}/categories");
    let body = |name: &str, member: &str, value: Value| {
        let mut body = json!({
            "name": name, "userId": user.id, "workspaceId": ROOT_WORKSPACE_ID,
            "createdAt": 1, "updatedAt": 1,
        });
        body[member] = value;
        body
    };
    let listed = || async { category_boards(&th.client, ROOT_WORKSPACE_ID).await.len() };
    let before = listed().await;
    for (member, value) in [
        ("createdAt", json!(i64::MAX)),
        ("createdAt", json!(i64::MIN)),
        ("createdAt", json!(-1)),
        ("createdAt", json!(MAX_TIME_MILLIS + 1)),
        ("updatedAt", json!(i64::MAX)),
        ("updatedAt", json!(-1)),
        ("sortOrder", json!(i64::MAX)),
        ("sortOrder", json!(2_147_483_648_i64)),
    ] {
        let asked = body("x", member, value.clone());
        let response = th.client.post(path, &asked).await;
        response.check_bad_request();
        let place = response.refused_at();
        assert_eq!(place, format!("/{member}"), "{member}: {value}");
    }
    assert_eq!(listed().await, before, "no refused category is stored");

    let mut at_the_ends = body("Ends", "createdAt", json!(MAX_TIME_MILLIS));
    at_the_ends["updatedAt"] = json!(MAX_TIME_MILLIS);
    at_the_ends["sortOrder"] = json!(2_147_483_647_i64);
    let kept: Category = th.client.post(path, &at_the_ends).await.created_json();
    let (times, last) = ((kept.created_at, kept.updated_at), MAX_TIME_MILLIS);
    assert_eq!(times, (last, last), "the last time is kept as it is");
    let next = body("Next", "sortOrder", json!(0));
    let next: Category = th.client.post(path, &next).await.created_json();
    let ends = th.app.category(&kept.id).await.expect("it is stored");
    let (was, now) = (kept.sort_order, ends.sort_order);
    let moved = now > was && next.sort_order < now;
    assert!(moved, "one made after it moves it down: {was} then {now}");
    th.teardown().await;
}

/// The refusals of creating a category.
#[tokio::test]
async fn create_category_refuses_invalid_requests() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let other = th.client2.me().await;
    let path = &format!("{ROOT_WS}/categories");
    let mut steps = steps_of(&th, &user.id);
    steps.name("other", &other.id);
    steps.name("root-id", ROOT_WORKSPACE_ID);
    // A category is made for the session's user and nobody else, whatever else the
    // body says.
    let for_another = r#"
POST {root}/categories {"name": "x", "userId": "{other}", "workspaceId": "{root-id}"} => OTHERS
POST {root}/categories {"name": "x", "workspaceId": "{root-id}"} => OTHERS
POST {root}/categories
    {"name": "x", "userId": "{other}", "workspaceId": "{root-id}", "type": "bogus"} => OTHERS
# Wrong-case field names are ignored as unknown, leaving `userId` absent.
POST {root}/categories {"name": "x", "userID": "{user}", "workspaceID": "{root-id}"} => OTHERS"#;
    let others = r#"403 | /detail is "a user makes categories for themselves only" | at /userId"#;
    steps.run(&for_another.replace("OTHERS", others)).await;

    // Another workspace than the path's: one that exists, one that does not, and text that
    // is no identifier.
    let elsewhere = r#"POST {root}/categories {"name": "x", "userId": "{user}", "workspaceId": "{at}"}
    => 400 | /detail is "workspaceId mismatch""#;
    let places = [TEST_WORKSPACE_ID, UNKNOWN_ID, "1"];
    steps.each("at", &places, elsewhere).await;

    let cases = r#"
# A blank name.
POST {root}/categories {"name": "  ", {mine}} => 400 | /detail is "the category has no name"
# A `null` name, no name and no string.
POST {root}/categories {"name": null, {mine}}
    => 400 | /detail is "invalid type: null, expected a string"
# A blank type, which is no type and not the default.
POST {root}/categories {"name": "x", {mine}, "type": " "}
    => 400 | /detail is "type must be \"system\" or \"custom\""
# A blank name and an unknown type: both are refused.
POST {root}/categories {"name": "", {mine}, "type": "bogus"}
    => 400 | /detail is "2 members of the request were refused""#;
    steps.run(cases).await;

    // A body that is no JSON object with members of the right types is a bad request.
    for malformed in [
        "{not json",
        "",
        "[]",
        "null",
        r#"{"name": 5}"#,
        r#"{"type": 5}"#,
    ] {
        let response = th.client.send_raw_body(Method::POST, path, malformed).await;
        response.check_bad_request();
        let kind = response.problem_type();
        assert_eq!(kind, "/problems/bad-request", "{malformed}");
    }

    // The server makes the identifier. A request that names one is refused whether or
    // not somebody has a category of that identifier: the answer must not tell.
    let theirs = category(ROOT_WORKSPACE_ID, &other.id, "Theirs");
    let theirs = create_category(&th.client2, &theirs).await;
    let named = r#"POST {root}/categories {"id": "{id}", "name": "x", {mine}}
    => 400 | /detail is "a new category cannot have an ID" | at /id"#;
    let named_ids = ["fresh", UNKNOWN_ID, theirs.id.as_str()];
    steps.each("id", &named_ids, named).await;
    let valid = r#"POST {root}/categories {"name": "x", {mine}} => 201"#;
    steps.run(valid).await;

    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let stored = names(&listed);
    assert_eq!(stored, ["x", "Boards"], "only the valid one was stored");

    th.teardown().await;
}

/// What changing a category answers and changes: the display name alone, while a
/// system category keeps its name and removed `collapsed` is rejected as an unknown
/// field. Another user's category, one of another workspace and one that does not exist
/// answer alike.
#[tokio::test]
async fn patch_category_changes_the_name_only_and_rejects_collapsed() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    // Read first: that makes the default category, which goes before the others.
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let mut listed = listed.into_iter();
    let system = listed.find(|entry| entry.category.category_type == CategoryType::System);
    let system = system.expect("the default category").category;
    let created = made(&th, &user.id, "Cat A").await;
    let path = format!("{ROOT_WS}/categories/{}", created.id);
    let mut steps = Steps::of(&th);
    steps.name("category", &created.id);
    steps.name("system", &system.id);

    let renamed = r#"
PATCH {root}/categories/{category} {"collapsed": true} => 400
PATCH {root}/categories/{category} {"name": " Cat A2 "} => 200"#;
    let updated: Category = steps.run(renamed).await.json();
    let mut expected = created.clone();
    expected.name = "Cat A2".to_owned();
    expected.updated_at = updated.updated_at;
    assert_eq!(updated, expected, "the name changed, and nothing else");

    let kept = r#"PATCH {root}/categories/{system} {"name": "Renamed"} => 200"#;
    let kept: Category = steps.run(kept).await.json();
    assert_eq!(kept.name, system.name, "a system category keeps its name");

    let theirs = category(ROOT_WORKSPACE_ID, &th.client2.me().await.id, "Theirs");
    let theirs = create_category(&th.client2, &theirs).await;
    steps.name("theirs", theirs.id);
    let refused = r#"
PATCH {ws}/categories/{category} {"name": "n"} => NONE
PATCH {root}/categories/{unknown} {"name": "n"} => NONE
PATCH {root}/categories/nope {"name": "n"} => NONE
PATCH {root}/categories/{theirs} {"name": "n"} => NONE
PATCH {root}/categories/{category} {"name": ""} => 400 | /detail is "the category has no name""#;
    steps.run(&refused.replace("NONE", NO_CATEGORY)).await;
    let malformed = th.client.send_raw_body(Method::PATCH, &path, "{nope").await;
    malformed.check_bad_request();
    let stored = th.app.category(&created.id).await.expect("it is stored");
    assert_eq!(stored, updated, "none of these changed the category");

    th.teardown().await;
}

/// What deleting a category answers, and its refusals.
#[tokio::test]
async fn delete_category_over_the_api() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let default_id = default_category(&th).await;
    let created = made(&th, &user.id, "Cat A").await;
    let mut steps = Steps::of(&th);
    steps.name("category", &created.id);
    steps.name("default", default_id);

    let refused = r#"
DELETE {root}/categories/{unknown} => NONE
DELETE {root}/categories/nope => NONE
# In another workspace than its own the category does not exist.
DELETE {ws}/categories/{category} => NONE
DELETE {root}/categories/{default} => 403 | /detail is "a system category cannot be deleted""#;
    steps.run(&refused.replace("NONE", NO_CATEGORY)).await;

    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(names(&listed), ["Cat A", "Boards"], "nothing was deleted");

    // A deletion has no result to answer with.
    let deleted = "DELETE {root}/categories/{category} => 204";
    steps.run(deleted).await;
    let error = th.app.category(&created.id).await;
    let error = error.expect_err("the category is gone from the store");
    assert!(error.is_not_found(), "not found: {error:?}");

    // It is gone: there is nothing to delete a second time.
    let gone = "DELETE {root}/categories/{category} => NONE";
    steps.run(&gone.replace("NONE", NO_CATEGORY)).await;

    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(names(&listed), ["Boards"], "the category is gone");

    th.teardown().await;
}

/// A reorder request must name the user's categories and nothing else.
#[tokio::test]
async fn reorder_categories_over_the_api() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let path = &format!("{ROOT_WS}/category-order");

    // With no categories, the empty order is accepted and answered with the empty
    // list, never `null`. The user has none before the first listing creates the
    // default one.
    let response = th.client.send_raw_body(Method::PUT, path, "[]").await;
    response.check_ok();
    assert_eq!(response.value(), json!([]), "the answer to the empty order");
    let nothing = th.client.send_raw_body(Method::PUT, path, "null").await;
    nothing.check_bad_request();

    let default_id = default_category(&th).await;
    let second = made(&th, &user.id, "Category 2").await;
    let third = made(&th, &user.id, "Category 3").await;
    let before = [third.id.as_str(), second.id.as_str(), default_id.as_str()];
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), before, "the order to begin with");
    let mut steps = Steps::of(&th);
    steps.name("default", &default_id);
    steps.name("second", &second.id);
    steps.name("third", &third.id);

    let refused = r#"
PUT {root}/category-order ["{default}", "{second}"] => BAD
PUT {root}/category-order ["{default}", "{second}", "zzz"] => BAD
PUT {root}/category-order ["{default}", "{second}", "{unknown}"] => BAD
PUT {root}/category-order ["{default}", "{second}", "{third}", "{third}"] => BAD
PUT {root}/category-order [] => BAD
PUT {root}/category-order null => BAD
PUT {root}/category-order {} => BAD
PUT {root}/category-order "reorder" => BAD"#;
    steps.run(&refused.replace("BAD", BAD_REQUEST)).await;
    let cut_short = th.client.send_raw_body(Method::PUT, path, "[").await;
    cut_short.check_bad_request();
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), before, "a refused order changes nothing");

    // Another user's order of these categories is refused: they are not theirs.
    category_boards(&th.client2, ROOT_WORKSPACE_ID).await;
    let theirs = r#"member: PUT {root}/category-order ["{default}"] => 400"#;
    steps.run(theirs).await;
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), before, "and changes nothing");

    let new_order = [default_id.as_str(), third.id.as_str(), second.id.as_str()];
    let reordered = r#"PUT {root}/category-order ["{default}", "{third}", "{second}"] => 200"#;
    let answer: Vec<String> = steps.run(reordered).await.json();
    assert_eq!(answer, new_order, "the answer");
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), new_order, "the new order");
    let places = listed.iter().map(|entry| entry.category.sort_order);
    let places: Vec<i64> = places.collect();
    let said = "the listing tells each category's place, from the first gap";
    assert_eq!(places, [10, 20, 30], "{said}");

    // Naming one category twice is refused with 400 and changes nothing.
    let twice = r#"PUT {root}/category-order ["{default}", "{default}", "{second}"] => 400"#;
    steps.run(twice).await;
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed), new_order, "unchanged after duplicate IDs");

    // A new category comes first, also after a reorder.
    let new = made(&th, &user.id, "New").await;
    let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(ids(&listed)[0], new.id, "the new category is first");

    th.teardown().await;
}

/// A board reorder request must name the boards of the category and nothing else.
#[tokio::test]
async fn reorder_category_containers_over_the_api() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    let default_id = default_category(&th).await;
    let created = made(&th, &user.id, "Cat A").await;
    let boards = open_boards(&th, ROOT_WORKSPACE_ID, 3).await;
    for board_id in &boards {
        file_board(&th.client, ROOT_WORKSPACE_ID, &created.id, board_id).await;
    }
    let path = format!("{ROOT_WS}/categories/{}/container-order", created.id);
    let order = async || {
        let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
        let boards = board_ids(entry(&listed, &created.id)).into_iter();
        boards.map(str::to_owned).collect::<Vec<_>>()
    };
    let mut steps = Steps::of(&th);
    steps.name("category", &created.id);
    steps.name("default", default_id);
    for (name, board) in ["a", "b", "c"].into_iter().zip(&boards) {
        steps.name(name, board);
    }

    let new_order = [boards[1].as_str(), boards[2].as_str(), boards[0].as_str()];
    let reordered =
        r#"PUT {root}/categories/{category}/container-order ["{b}", "{c}", "{a}"] => 200"#;
    let answer: Vec<String> = steps.run(reordered).await.json();
    assert_eq!(answer, new_order, "the answer");
    assert_eq!(order().await, new_order, "the new order");

    let refused = r#"
PUT {root}/categories/{category}/container-order ["{a}", "{b}"] => BAD
PUT {root}/categories/{category}/container-order ["{a}", "{b}", "other"] => BAD
PUT {root}/categories/{category}/container-order ["{a}", "{b}", "{unknown}"] => BAD
PUT {root}/categories/{category}/container-order [] => BAD
PUT {root}/categories/{category}/container-order null => BAD
PUT {root}/categories/{category}/container-order {} => BAD"#;
    steps.run(&refused.replace("BAD", BAD_REQUEST)).await;
    let cut_short = th.client.send_raw_body(Method::PUT, &path, "{").await;
    cut_short.check_bad_request();
    assert_eq!(order().await, new_order, "a refused order changes nothing");

    // A category of another workspace than the path's, and one that does not exist.
    let elsewhere = r#"
PUT {ws}/categories/{category}/container-order ["{b}", "{c}", "{a}"] => NONE
PUT {root}/categories/{unknown}/container-order ["{b}", "{c}", "{a}"] => NONE
PUT {root}/categories/nope/container-order ["{b}", "{c}", "{a}"] => NONE"#;
    steps.run(&elsewhere.replace("NONE", NO_CATEGORY)).await;
    assert_eq!(order().await, new_order, "a refused order changes nothing");

    // The empty order of an empty category is answered with the empty list, not `null`.
    let empty = path.replace(&created.id, steps.named("default"));
    let response = th.client.send_raw_body(Method::PUT, &empty, "[]").await;
    response.check_ok();
    assert_eq!(response.value(), json!([]), "the answer to the empty order");

    // A deleted category has no boards to order.
    let deleted = r#"
DELETE {root}/categories/{category} => 204
PUT {root}/categories/{category}/container-order ["{b}", "{c}", "{a}"] => NONE"#;
    steps.run(&deleted.replace("NONE", NO_CATEGORY)).await;

    th.teardown().await;
}

/// Filing a board under a category: the answer, the move, and the refusals.
#[tokio::test]
async fn update_category_container_over_the_api() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.me_as_no_admin(&th.client).await;
    let board = board_with_admin(&th, ROOT_WORKSPACE_ID, &user.id).await;
    let default_id = default_category(&th).await;
    let created = made(&th, &user.id, "Cat A").await;
    let places = async || {
        let listed = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
        let of = |id: &str| -> Vec<String> {
            let boards = board_ids(entry(&listed, id)).into_iter();
            boards.map(str::to_owned).collect()
        };
        (of(&created.id), of(&default_id))
    };
    let at_first = (vec![], vec![board.id.clone()]);
    let moved = (vec![board.id.clone()], vec![]);
    let began = places().await;
    assert_eq!(began, at_first, "the board starts in the default category");
    let mut steps = Steps::of(&th);
    steps.name("board", &board.id);
    steps.name("category", &created.id);
    steps.name("default", &default_id);

    let filed = "PUT {root}/categories/{category}/containers/{board} {} => 204";
    steps.run(filed).await;
    assert_eq!(places().await, moved, "the board moved");

    // A nonexistent, cross-workspace, or deleted category is refused without moving the board.
    let deleted = made(&th, &user.id, "Deleted").await;
    steps.name("deleted", &deleted.id);
    steps.run("DELETE {root}/categories/{deleted} => 204").await;
    for category in [
        "{root}/categories/{unknown}",
        "{root}/categories/nope",
        "{ws}/categories/{default}",
        "{root}/categories/{deleted}",
    ] {
        let refused = format!("PUT {category}/containers/{{board}} {{}} => {NO_CATEGORY}");
        steps.run(&refused).await;
        assert_eq!(places().await, moved, "the board stays after {category}");
    }

    // Only a board the user can see may be filed in a category.
    let private = board_of_somebody_else(&th, ROOT_WORKSPACE_ID).await;
    let unseen = r#"PUT {root}/categories/{default}/containers/{it} {}
    => 404 | /detail is "board not found""#;
    let boards = [UNKNOWN_ID, "no-such-board", private.as_str()];
    steps.each("it", &boards, unseen).await;
    assert_eq!(places().await, moved, "nothing was filed");

    th.teardown().await;
}

/// The orders have paths of their own, so no word is reserved where the category
/// routes have an identifier: `reorder` there names a category or a board like any
/// other text, and no category or board has it for an identifier.
#[tokio::test]
async fn the_word_reorder_is_an_identifier_like_any_other() {
    let th = Setup::native().start().await.init_basic().await;
    let user = th.client.me().await;
    category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let created = made(&th, &user.id, "Cat A").await;
    let board = board_with_admin(&th, ROOT_WORKSPACE_ID, &user.id).await;
    file_board(&th.client, ROOT_WORKSPACE_ID, &created.id, &board.id).await;
    let before = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    let mut steps = Steps::of(&th);
    steps.name("category", &created.id);

    // Among the categories: a change and a deletion of the category `reorder`. Among the
    // boards of a category: the place of the board `reorder`, which takes `PUT` alone
    // (treating `reorder` as a container ID, never a reorder route).
    let as_identifier = r#"
PATCH {root}/categories/reorder {"name": "Renamed"} => NONE
DELETE {root}/categories/reorder => NONE
PUT {root}/categories/{category}/containers/reorder {} => 404 | /detail is "board not found"
DELETE {root}/categories/{category}/containers/reorder => PUTS"#;
    let as_identifier = as_identifier.replace("NONE", NO_CATEGORY);
    let response = steps.run(&as_identifier.replace("PUTS", NOT_ALLOWED)).await;
    assert_eq!(response.header("allow"), "PUT", "what the path takes");

    let after = category_boards(&th.client, ROOT_WORKSPACE_ID).await;
    assert_eq!(after, before, "none of these changed anything");

    // The paths of the orders take `PUT` and nothing else.
    for order in [
        "DELETE {root}/category-order",
        "POST {root}/categories/{category}/container-order",
    ] {
        let response = steps.run(&format!("{order} => {NOT_ALLOWED}")).await;
        assert_eq!(response.header("allow"), "PUT", "what the path takes");
    }

    th.teardown().await;
}
