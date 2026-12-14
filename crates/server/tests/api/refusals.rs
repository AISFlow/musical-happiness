//! A check of a request's own shape tells of everything it refuses at once: every
//! entry of `errors` with where it is, what is wrong and why.

use fvoci_model::{
    CATEGORY_NAME_MAX_CHARS, CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS,
    CategoryType, Container, ContainerVisibility, PROPERTY_NAME_MAX_CHARS, new_id,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use fvoci_store::testing::time_sql;

/// The entries of `errors` as `(place, reason)`, in their order.
#[track_caller]
fn refused(response: &ApiResponse) -> Vec<(String, String)> {
    let places = response.refused_places();
    let body = response.value();
    let reasons = body["errors"].as_array().map_or_default(|errors| {
        errors
            .iter()
            .map(|entry| entry["reason"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    });
    places.into_iter().zip(reasons).collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(place, reason)| ((*place).to_owned(), (*reason).to_owned()))
        .collect()
}

/// A registration whose chosen handle, email address, password and organization name are all
/// wrong is told of all four in one answer, and of a fifth with them; nothing is registered.
/// (A blank handle is none chosen: the address makes one.)
#[tokio::test]
async fn a_registration_is_told_of_every_member_that_is_wrong_at_once() {
    let th = Setup::native().start().await;
    let anonymous = th.anonymous();

    let response = anonymous
        .post(
            "/register",
            &json!({"username": "a@b", "email": "not-an-address", "password": "short"}),
        )
        .await;
    response.check_error(
        StatusCode::BAD_REQUEST,
        "4 members of the request were refused",
    );
    assert_eq!(
        response.value()["errors"],
        json!([
            {"pointer": "/username", "reason": "invalid_characters"},
            {"pointer": "/email", "reason": "invalid_format"},
            {"pointer": "/password", "reason": "too_short"},
            {"pointer": "/organizationName", "reason": "required"},
        ]),
        "each member with its place and cause, and no prose, in the order of the members"
    );

    // A blank handle is none chosen, and no refusal.
    let response = anonymous
        .post(
            "/register",
            &json!({
                "username": "", "email": "", "password": "", "displayName": "a\u{202e}b",
            }),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/email", "required"),
            ("/displayName", "invalid_characters"),
            ("/password", "required"),
            ("/organizationName", "required"),
        ])
    );

    // An address that has the form of one and is too long is told as that.
    let response = anonymous
        .post(
            "/register",
            &json!({
                "username": "pam", "email": format!("{}@sample.com", "a".repeat(250)),
                "password": "Pa$$word1", "organizationName": "\u{202e}ours",
            }),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/email", "too_long"),
            ("/organizationName", "invalid_characters")
        ])
    );
    assert!(
        response.value()["errors"][0].get("detail").is_none(),
        "no prose detail on an entry: {}",
        response.value()
    );

    // One member wrong: the answer's detail is that member's.
    let response = anonymous
        .post(
            "/register",
            &json!({
                "username": "pam", "email": "pam@sample.com", "password": "short",
                "organizationName": "Ours",
            }),
        )
        .await;
    response.check_error(
        StatusCode::BAD_REQUEST,
        "password must be at least 8 characters",
    );
    assert_eq!(refused(&response), pairs(&[("/password", "too_short")]));

    // Nothing was registered: the next one is still the first user, the administrator.
    let made: Value = anonymous
        .post(
            "/register",
            &json!({
                "username": "pam", "email": "pam@sample.com", "password": "Pa$$word1",
                "organizationName": "Ours",
            }),
        )
        .await
        .created_json();
    assert_eq!(made["isAdmin"], json!(true), "{made}");
    th.teardown().await;
}

/// The other requests about the user: a change of the password, of the account, of the
/// settings and of the client state each list everything they refuse.
#[tokio::test]
async fn the_requests_of_a_user_list_everything_they_refuse() {
    let th = Setup::native().start().await.init_basic().await;

    let response = th
        .client
        .post(
            "/users/me/password",
            &json!({"oldPassword": "", "newPassword": "short"}),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[("/oldPassword", "required"), ("/newPassword", "too_short")])
    );

    let response = th
        .client
        .patch(
            "/users/me",
            &json!({"customName": 7, "username": 7, "email": "x"}),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/customName", "invalid"),
            ("/email", "unknown"),
            ("/username", "invalid"),
        ]),
        "in the order of the names"
    );

    // A name of the client's own is never echoed into the message; the pointer names it.
    let long = "n".repeat(300);
    let response = th.client.patch("/users/me", &json!({&long: 1})).await;
    response.check_error(StatusCode::BAD_REQUEST, "unknown member");
    assert_eq!(
        response.value()["errors"],
        json!([{"pointer": format!("/{long}"), "reason": "unknown"}]),
        "the code and exact place, with no prose and no echoed request text"
    );

    let before = th.client.get("/users/me/settings").await.value();
    let response = th
        .client
        .patch(
            "/users/me/settings",
            &json!({"theme": "sepia", "locale": "ko", "density": "compact", "haptics": 1}),
        )
        .await;
    response.check_error(
        StatusCode::BAD_REQUEST,
        "3 members of the request were refused",
    );
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/haptics", "invalid"),
            ("/locale", "unknown"),
            ("/theme", "invalid"),
        ])
    );
    assert_eq!(
        th.client.get("/users/me/settings").await.value(),
        before,
        "the member that was fine is not stored either"
    );

    let response = th
        .client
        .patch(
            "/users/me/client-state",
            &json!({"updatedFields": {
                "fine": "x", "no good": "x", "a/b": "x", "long": "x".repeat(4097),
            }}),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/updatedFields/a~1b", "invalid_characters"),
            ("/updatedFields/long", "too_long"),
            ("/updatedFields/no good", "invalid_characters"),
        ]),
        "each entry where it is, the name written as a JSON Pointer writes it"
    );
    th.teardown().await;
}

/// The requests about the cards of a board: the parameters of their list, the property
/// values of a card, and its document.
#[tokio::test]
async fn the_requests_of_cards_list_everything_they_refuse() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);

    let response = th.client.get(&format!("{cards}?page=x&perPage=1.5")).await;
    response.check_error(
        StatusCode::BAD_REQUEST,
        "2 things of the request were refused",
    );
    assert_eq!(
        response.value()["errors"],
        json!([
            {"parameter": "page", "reason": "invalid"},
            {"parameter": "perPage", "reason": "invalid"},
        ])
    );

    let values = json!({"fine": "text", "number": 7, "flag": true, "list": ["a", 1]});
    let response = th
        .client
        .post(
            &cards,
            &json!({"title": "Card", "icon": "ab", "boardId": "another", "properties": values}),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/icon", "invalid"),
            ("/properties/flag", "invalid"),
            ("/properties/list", "invalid"),
            ("/properties/number", "invalid"),
            ("/boardId", "invalid"),
        ]),
        "the icon and the board with the values"
    );
    let made: Value = th
        .client
        .post(&cards, &json!({"title": "Card"}))
        .await
        .created_json();
    let card = made["id"].as_str().expect("an id");
    let response = th
        .client
        .patch(
            &format!("{TEST_WS}/cards/{card}"),
            &json!({
                "icon": "ab", "body": {"type": "doc", "content": [{"type": "paragraph"}]},
                "updatedProperties": values, "deletedProperties": ["flag"],
            }),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/readAt", "required"),
            ("/icon", "invalid"),
            ("/updatedProperties/list", "invalid"),
            ("/updatedProperties/number", "invalid"),
        ]),
        "the icon and the missing readAt with the values; a value the patch also deletes \
         is not looked at"
    );
    check_more(&th.client, card).await;

    // A document that may not be stored is told of by its first node that is refused.
    let document = json!({"type": "doc", "content": [
        {"type": "paragraph"}, {"type": "table"}, {"type": "table"},
    ]});
    let response = th
        .client
        .post(&cards, &json!({"title": "Card", "body": document}))
        .await;
    response.check_bad_request();
    assert_eq!(response.refused_at(), "/body/content/1");

    th.teardown().await;
}

/// A value that is set and deleted in one patch is gone, whatever it was, as before; and
/// of more refusals than an answer lists the first hundred are listed, and the detail
/// says so.
async fn check_more(client: &crate::common::Client, card: &str) {
    client
        .patch(
            &format!("{TEST_WS}/cards/{card}"),
            &json!({"updatedProperties": {"flag": true}, "deletedProperties": ["flag"]}),
        )
        .await
        .check_ok();

    let many: serde_json::Map<String, Value> =
        (0..150).map(|n| (format!("p{n:03}"), json!(n))).collect();
    let response = client
        .patch(
            &format!("{TEST_WS}/cards/{card}"),
            &json!({"updatedProperties": many}),
        )
        .await;
    response.check_error(
        StatusCode::BAD_REQUEST,
        "150 members of the request were refused; the first 100 are listed",
    );
    assert_eq!(
        response.refused_places().len(),
        100,
        "no more entries than an answer lists"
    );
}

/// The opening of an upload and the change of the sharing of a board.
#[tokio::test]
async fn an_upload_and_the_sharing_list_everything_they_refuse() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let response = crate::common::Client::send(
        th.client
            .request(reqwest::Method::POST, &format!("{TEST_WS}/uploads"))
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", "-1"),
    )
    .await;
    response.check_bad_request();
    assert_eq!(response.refused_at(), "header Upload-Length");

    let response = th
        .client
        .post(
            &format!("{TEST_WS}/containers/{}/public-link", board.id),
            &json!({"token": "mine", "regenerate": "yes"}),
        )
        .await;
    response.check_bad_request();
    assert_eq!(
        refused(&response),
        pairs(&[
            ("/token", "invalid"),
            ("/enabled", "required"),
            ("/regenerate", "invalid"),
        ])
    );
    th.teardown().await;
}

/// The first user's name for the organization is its first workspace's too: where the
/// organization was given another workspace of that name before anybody signed up, it
/// is refused as taken, at the name, and nobody is made.
#[tokio::test]
async fn the_first_user_is_told_the_organizations_name_is_another_workspaces() {
    let th = Setup::native().start().await;
    th.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "INSERT INTO workspaces (id, settings, created_at, updated_at, org_id, name) \
             SELECT '{}', '{{}}', {at}, {at}, org_id, 'Design' FROM workspaces WHERE id = '{}'",
            fvoci_model::new_id(),
            crate::common::ROOT_WORKSPACE_ID,
            at = time_sql(1)
        ))
        .await
        .expect("another workspace of the organization");
    let register = async |name: &str| {
        th.anonymous()
            .post(
                "/register",
                &json!({
                    "username": "first", "email": "first@sample.com",
                    "password": crate::common::PASSWORD, "organizationName": name,
                }),
            )
            .await
    };

    let taken = register("Design").await;
    taken.check_status(StatusCode::CONFLICT);
    assert_eq!(taken.error_reason(), "workspace_name_taken");
    assert_eq!(taken.refused_at(), "/organizationName");
    assert_eq!(
        th.app.registered_user_count().await.expect("user count"),
        0,
        "nobody is made"
    );
    register("Design studio").await.check_created();
    th.teardown().await;
}

/// A course schedule refusal sends typed reason codes (`out_of_range`, `too_long`,
/// `invalid`) with pointers and no prose `detail` on `errors` entries.
#[tokio::test]
async fn a_course_schedule_sends_typed_reason_codes_without_entry_prose() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let made = th
        .client
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "open", "title": "Plan"}),
        )
        .await;
    made.check_created();
    let course = made.value()["id"].as_str().expect("course id").to_owned();
    let schedule = format!("{TEST_WS}/courses/{course}/schedule");

    for (sent, expected) in [
        (
            json!({"startDate": "2026-12-01", "targetDate": "2026-12-10", "studyDays": 0}),
            json!([{"pointer": "/studyDays", "reason": "out_of_range"}]),
        ),
        (
            json!({"startDate": "2020-01-01", "targetDate": "2035-01-01", "studyDays": 31}),
            json!([{"pointer": "/targetDate", "reason": "too_long"}]),
        ),
        (
            json!({"startDate": "2026-12-05", "targetDate": "2026-12-06", "studyDays": 31}),
            json!([{"pointer": "/studyDays", "reason": "invalid"}]),
        ),
    ] {
        let response = th.client.put(&schedule, &sent).await;
        response.check_bad_request();
        assert_eq!(response.value()["errors"], expected, "{sent}");
    }
    let bad_unit = th
        .client
        .post(
            &format!("{TEST_WS}/courses/{course}/units"),
            &json!({"title": "U", "amount": 0}),
        )
        .await;
    bad_unit.check_bad_request();
    assert_eq!(
        bad_unit.value()["errors"],
        json!([{"pointer": "/amount", "reason": "out_of_range"}])
    );

    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let long_key = "p".repeat(300);
    let bad_prop = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Card", "properties": {&long_key: 7}}),
        )
        .await;
    bad_prop.check_bad_request();
    assert_eq!(
        bad_prop.value()["errors"],
        json!([{"pointer": format!("/properties/{long_key}"), "reason": "invalid"}])
    );
    assert!(
        !bad_prop.value()["detail"]
            .as_str()
            .unwrap_or_default()
            .contains(&long_key),
        "property key must not be echoed into detail: {}",
        bad_prop.value()
    );
    th.teardown().await;
}

/// Card template default property mismatches (`InvalidTypedValue`, `ComputedValue`) land
/// on `/defaultProperties/<id>`, and relation links with unknown fields do not echo the
/// submitted field key in prose.
#[tokio::test]
async fn card_template_and_relation_link_refusals_use_pointers_without_echoing_keys() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let made = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": "Templates",
                "cardProperties": [
                    {"id": "score", "name": "Score", "type": "number"},
                    {"id": "calc", "name": "Calc", "type": "formula", "formula": "1 + 1"},
                    {"id": "rel", "name": "Rel", "type": "relation"}
                ]
            }),
        )
        .await;
    made.check_created();
    let board_id = made.value()["id"].as_str().expect("board id").to_owned();
    let templates_url = format!("{TEST_WS}/boards/{board_id}/card-templates");

    for (prop_id, prop_val) in [("score", json!("not-a-number")), ("calc", json!("2"))] {
        let response = th
            .client
            .post(
                &templates_url,
                &json!({
                    "name": "Daily",
                    "defaultProperties": { prop_id: prop_val }
                }),
            )
            .await;
        response.check_bad_request();
        assert_eq!(
            response.value()["errors"],
            json!([{"pointer": format!("/defaultProperties/{prop_id}"), "reason": "invalid"}]),
            "{prop_id}: {}",
            response.value()
        );
        assert!(
            !response.value()["detail"]
                .as_str()
                .unwrap_or_default()
                .contains(prop_id),
            "template property ID must not be echoed into detail: {}",
            response.value()
        );
    }

    let secret_field = "clientUnknownRelationKey";
    let bad_rel = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({
                "title": "Linked",
                "properties": {"rel": [{"card": "c1", secret_field: 1}]}
            }),
        )
        .await;
    bad_rel.check_bad_request();
    assert_eq!(
        bad_rel.value()["errors"],
        json!([{"pointer": "/properties/rel", "reason": "invalid"}])
    );
    assert!(
        !bad_rel.value()["detail"]
            .as_str()
            .unwrap_or_default()
            .contains(secret_field),
        "unknown relation link field must not be echoed into detail: {}",
        bad_rel.value()
    );
    th.teardown().await;
}

async fn check_category_name_bounds(client: &Client, user_id: &str) {
    let at_cat = "분".repeat(CATEGORY_NAME_MAX_CHARS);
    let over_cat = "분".repeat(CATEGORY_NAME_MAX_CHARS + 1);

    let bad_cat = client
        .post(
            &format!("{TEST_WS}/categories"),
            &json!({ "name": over_cat, "userId": user_id, "workspaceId": TEST_WORKSPACE_ID }),
        )
        .await;
    bad_cat.check_bad_request();
    assert_eq!(
        refused(&bad_cat),
        pairs(&[("/name", "too_long")]),
        "overlong category create names /name with too_long"
    );

    let created_cat: Value = client
        .post(
            &format!("{TEST_WS}/categories"),
            &json!({ "name": at_cat, "userId": user_id, "workspaceId": TEST_WORKSPACE_ID }),
        )
        .await
        .created_json();
    let cat_id = created_cat["id"].as_str().expect("category id");

    let bad_cat_patch = client
        .patch(
            &format!("{TEST_WS}/categories/{cat_id}"),
            &json!({ "name": over_cat }),
        )
        .await;
    bad_cat_patch.check_bad_request();
    assert_eq!(
        refused(&bad_cat_patch),
        pairs(&[("/name", "too_long")]),
        "overlong category patch names /name with too_long"
    );
}

/// Container title/description (create + patch), category name (create + patch), and card
/// property name (create + patch) refuse `N + 1` characters with 400 and accept `N`.
#[tokio::test]
async fn container_category_and_property_name_bounds_refuse_over_limit_with_400() {
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await;

    let at_title = "가".repeat(CONTAINER_TITLE_MAX_CHARS);
    let over_title = "가".repeat(CONTAINER_TITLE_MAX_CHARS + 1);
    let at_desc = "한".repeat(CONTAINER_DESCRIPTION_MAX_CHARS);
    let over_desc = "한".repeat(CONTAINER_DESCRIPTION_MAX_CHARS + 1);
    let at_prop = "속".repeat(PROPERTY_NAME_MAX_CHARS);
    let over_prop = "속".repeat(PROPERTY_NAME_MAX_CHARS + 1);

    let bad_title = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({ "visibility": "open", "title": over_title }),
        )
        .await;
    assert_too_long(&bad_title, "/title", CONTAINER_TITLE_MAX_CHARS);

    let bad_desc = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({ "visibility": "open", "title": "ok", "description": over_desc }),
        )
        .await;
    assert_too_long(&bad_desc, "/description", CONTAINER_DESCRIPTION_MAX_CHARS);

    let bad_prop = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "visibility": "open",
                "title": "ok",
                "cardProperties": [{ "id": "p1", "name": over_prop, "type": "text" }],
            }),
        )
        .await;
    assert_too_long(&bad_prop, "/cardProperties/0/name", PROPERTY_NAME_MAX_CHARS);

    let created: Value = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "visibility": "open",
                "title": at_title,
                "description": at_desc,
                "cardProperties": [{ "id": "p1", "name": at_prop, "type": "text" }],
            }),
        )
        .await
        .created_json();
    let board_id = created["id"].as_str().expect("board id");
    let patch_path = format!("{TEST_WS}/containers/{board_id}");

    let bad_patch_title = th
        .client
        .patch(&patch_path, &json!({ "title": over_title }))
        .await;
    assert_too_long(&bad_patch_title, "/title", CONTAINER_TITLE_MAX_CHARS);

    let bad_patch_desc = th
        .client
        .patch(&patch_path, &json!({ "description": over_desc }))
        .await;
    assert_too_long(
        &bad_patch_desc,
        "/description",
        CONTAINER_DESCRIPTION_MAX_CHARS,
    );

    let bad_patch_prop = th
        .client
        .patch(
            &patch_path,
            &json!({
                "updatedCardProperties": [{ "id": "p2", "name": over_prop, "type": "text" }],
            }),
        )
        .await;
    assert_too_long(
        &bad_patch_prop,
        "/updatedCardProperties/0/name",
        PROPERTY_NAME_MAX_CHARS,
    );

    check_category_name_bounds(&th.client, &me.id).await;
    check_system_category_patch_ignores_overlong_name(&th, &me.id).await;
    check_duplicate_and_two_way_relation_at_title_limit(&th.client, board_id).await;
    th.teardown().await;
}

#[track_caller]
fn assert_too_long(res: &ApiResponse, pointer: &str, limit: usize) {
    res.check_bad_request();
    assert_eq!(refused(res), pairs(&[(pointer, "too_long")]), "{pointer}");
    assert_eq!(res.value()["limit"], json!(limit), "{pointer} limit");
}

async fn check_system_category_patch_ignores_overlong_name(
    th: &crate::common::TestServer,
    user_id: &str,
) {
    let over_cat = "분".repeat(CATEGORY_NAME_MAX_CHARS + 1);
    let system = th
        .app
        .user_category_containers(user_id, TEST_WORKSPACE_ID)
        .await
        .expect("list categories")
        .into_iter()
        .map(|entry| entry.category)
        .find(|category| category.category_type == CategoryType::System)
        .expect("default system category");
    let patched: Value = th
        .client
        .patch(
            &format!("{TEST_WS}/categories/{}", system.id),
            &json!({ "name": over_cat }),
        )
        .await
        .ok_json();
    assert_eq!(patched["name"], json!(system.name), "{patched}");
}

async fn check_duplicate_and_two_way_relation_at_title_limit(client: &Client, max_board_id: &str) {
    let duplicated: Value = client
        .post(
            &format!("{TEST_WS}/containers/{max_board_id}/duplicate"),
            &json!({}),
        )
        .await
        .created_json();
    let copy_title = duplicated["containers"][0]["title"]
        .as_str()
        .expect("duplicated board title");
    assert!(
        copy_title.chars().count() <= CONTAINER_TITLE_MAX_CHARS,
        "{copy_title}"
    );
    assert!(copy_title.ends_with(" copy"), "{copy_title}");

    let long_source_title = "보".repeat(230);
    let source: Value = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({ "visibility": "open", "title": long_source_title }),
        )
        .await
        .created_json();
    let source_id = source["id"].as_str().expect("source id");
    let target: Value = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({ "visibility": "open", "title": "Target" }),
        )
        .await
        .created_json();
    let target_id = target["id"].as_str().expect("target id");

    let prop_ab = new_id();
    let prop_ba = new_id();
    client
        .patch(
            &format!("{TEST_WS}/containers/{source_id}"),
            &json!({
                "updatedCardProperties": [{
                    "id": prop_ab,
                    "name": "Links",
                    "type": "relation",
                    "pairedBoardId": target_id,
                    "pairedPropertyId": prop_ba,
                }],
            }),
        )
        .await
        .check_ok();
    let reloaded_target: Container = client
        .get(&format!("{TEST_WS}/containers/{target_id}"))
        .await
        .ok_json();
    let reciprocal = reloaded_target
        .card_properties
        .iter()
        .find(|prop| prop.id == prop_ba)
        .expect("reciprocal property");
    assert_eq!(
        reciprocal.name.chars().count(),
        PROPERTY_NAME_MAX_CHARS,
        "default reciprocal name clamped to PROPERTY_NAME_MAX_CHARS: {}",
        reciprocal.name
    );
    assert_eq!(
        reciprocal.name,
        "보".repeat(PROPERTY_NAME_MAX_CHARS),
        "default reciprocal name keeps the leading 200 chars of the source board title"
    );

    check_paired_property_name_bounds(client, source_id, target_id, &prop_ab, &prop_ba).await;
}

async fn check_paired_property_name_bounds(
    client: &Client,
    source_id: &str,
    target_id: &str,
    prop_ab: &str,
    prop_ba: &str,
) {
    let over_paired = "속".repeat(PROPERTY_NAME_MAX_CHARS + 1);
    let bad_paired = client
        .patch(
            &format!("{TEST_WS}/containers/{source_id}"),
            &json!({
                "updatedCardProperties": [{
                    "id": prop_ab,
                    "name": "Links",
                    "type": "relation",
                    "pairedBoardId": target_id,
                    "pairedPropertyId": prop_ba,
                }],
                "pairedPropertyNames": { prop_ab: over_paired },
            }),
        )
        .await;
    assert_too_long(
        &bad_paired,
        &format!("/pairedPropertyNames/{prop_ab}"),
        PROPERTY_NAME_MAX_CHARS,
    );

    let escaped_paired = client
        .patch(
            &format!("{TEST_WS}/containers/{source_id}"),
            &json!({ "pairedPropertyNames": { "a/b~c": over_paired } }),
        )
        .await;
    assert_too_long(
        &escaped_paired,
        "/pairedPropertyNames/a~1b~0c",
        PROPERTY_NAME_MAX_CHARS,
    );
}

/// Deliverable 6 (`#394`/`#395`): invalid `groupValue` on `moveViewCards` points at
/// `/groupValue`, and `formula-preview` exceeding `MAX_COMPUTED_PROPERTIES` returns 400
/// with `reason = "too_many_computed_properties"` and `limit`.
#[tokio::test]
async fn card_moves_points_at_group_value_and_formula_preview_reports_computed_limit() {
    let th = Setup::native().start().await.init_basic().await;
    let mut props: Vec<Value> = (0..fvoci_model::computed::MAX_COMPUTED_PROPERTIES)
        .map(|i| {
            json!({
                "id": format!("f{i}"),
                "name": format!("F{i}"),
                "type": "formula",
                "formula": "1",
            })
        })
        .collect();
    props.push(json!({
        "id": "status",
        "name": "Status",
        "type": "select",
        "options": [{"id": "open", "label": "Open", "color": "default"}],
    }));
    let board: Value = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "visibility": "open",
                "title": "Moves & Formulas",
                "cardProperties": props,
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");
    let view_id = crate::card_moves::view_of(&th.client, board_id).await;
    let card: Value = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "Card 1"}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("card id");

    let bad_move = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/views/{view_id}/card-moves"),
            &json!({
                "cardIds": [card_id],
                "groupPropertyId": "status",
                "groupValue": {"not": "a select string"},
            }),
        )
        .await;
    bad_move.check_bad_request();
    assert_eq!(refused(&bad_move), pairs(&[("/groupValue", "invalid")]));

    let bad_preview = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/formula-preview"),
            &json!({"formula": "1 + 1"}),
        )
        .await;
    bad_preview.check_bad_request();
    let preview_body = bad_preview.value();
    assert_eq!(
        preview_body["reason"],
        json!("too_many_computed_properties"),
        "{preview_body}"
    );
    assert_eq!(
        preview_body["limit"],
        json!(fvoci_model::computed::MAX_COMPUTED_PROPERTIES),
        "{preview_body}"
    );
    assert!(
        preview_body.get("errors").is_none(),
        "formula-preview computed cap must not attach /cardProperties pointer: {preview_body}"
    );

    // Copy-to-workspace with a 256-char or padded 255+space title returns 400 at /title.
    for over_copy in [
        "복".repeat(CONTAINER_TITLE_MAX_CHARS + 1),
        format!("{} ", "복".repeat(CONTAINER_TITLE_MAX_CHARS)),
    ] {
        let bad_copy = th
            .client
            .post(
                &format!("{TEST_WS}/containers/{board_id}/copy-to-workspace"),
                &json!({"targetWorkspaceId": TEST_WORKSPACE_ID, "title": over_copy}),
            )
            .await;
        assert_too_long(&bad_copy, "/title", CONTAINER_TITLE_MAX_CHARS);
    }
    th.teardown().await;
}
