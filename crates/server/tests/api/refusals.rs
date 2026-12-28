//! A check of a request's own shape tells of everything it refuses at once: every
//! entry of `errors` with where it is, what is wrong and why.

use fvoci_model::computed::MAX_COMPUTED_PROPERTIES;
use fvoci_model::{
    CATEGORY_NAME_MAX_CHARS, CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS,
    CategoryType, PROPERTY_NAME_MAX_CHARS, new_id,
};
use fvoci_store::testing::time_sql;
use reqwest::Method;
use serde_json::{Map, Value, json};

use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::steps::Steps;

/// A registration whose chosen handle, email address, password and organization name are all
/// wrong is told of all four in one answer, and of a fifth with them; nothing is registered.
/// (A blank handle is none chosen: the address makes one.)
#[tokio::test]
async fn a_registration_is_told_of_every_member_that_is_wrong_at_once() {
    let th = Setup::native().start().await;
    let mut steps = Steps::asked_by(&th.anonymous());
    steps.name("long", "a".repeat(250));
    // Each member with its place and cause, and no prose, in the order of the members; a
    // blank handle is no refusal; an address that has the form of one and is too long is
    // told as that; where one member is wrong, the answer's detail is that member's.
    // Nothing was registered: the last one is still the first user, the administrator.
    let asked = r#"
POST /register {"username": "a@b", "email": "not-an-address", "password": "short"} => 400
  | /detail is "4 members of the request were refused" | /errors is [
  {"pointer": "/username", "reason": "invalid_characters"}, {"pointer": "/email", "reason": "invalid_format"},
  {"pointer": "/password", "reason": "too_short"}, {"pointer": "/organizationName", "reason": "required"}]
POST /register {"username": "", "email": "", "password": "", "displayName": "a\u202eb"} => 400
  | refuses /email required, /displayName invalid_characters, /password required, /organizationName required
POST /register {"username": "pam", "email": "{long}@sample.com", "password": "{password}",
  "organizationName": "\u202eours"} => 400 | /errors is [
  {"pointer": "/email", "reason": "too_long"}, {"pointer": "/organizationName", "reason": "invalid_characters"}]
POST /register {"username": "pam", "email": "pam@sample.com", "password": "short", "organizationName": "Ours"} => 400
  | /detail is "password must be at least 8 characters" | refuses /password too_short
POST /register {"username": "pam", "email": "pam@sample.com", "password": "{password}",
  "organizationName": "Ours"} => 201 | /isAdmin is true"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The other requests about the user: a change of the password, of the account, of the
/// settings and of the client state each list everything they refuse.
#[tokio::test]
async fn the_requests_of_a_user_list_everything_they_refuse() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.name("long", "n".repeat(300));
    steps.name("too-long", "x".repeat(4097));
    // In the order of the names. A name of the client's own is never echoed into the message;
    // the pointer names it. The setting that was fine is not stored either. Each entry of the
    // state is where it is, the name written as a JSON Pointer writes it.
    let asked = r#"
POST /users/me/password {"oldPassword": "", "newPassword": "short"} => 400
  | refuses /oldPassword required, /newPassword too_short
PATCH /users/me {"customName": 7, "username": 7, "email": "x"} => 400
  | refuses /customName invalid, /email unknown, /username invalid
PATCH /users/me {"{long}": 1} => 400 | /detail is "unknown member"
  | /errors is [{"pointer": "/{long}", "reason": "unknown"}]
GET /users/me/settings => 200 | settings=/
PATCH /users/me/settings {"theme": "sepia", "locale": "ko", "density": "compact", "haptics": 1} => 400
  | /detail is "3 members of the request were refused" | refuses /haptics invalid, /locale unknown, /theme invalid
GET /users/me/settings => 200 | is {settings}
PATCH /users/me/client-state {"updatedFields": {"fine": "x", "no good": "x", "a/b": "x", "long": "{too-long}"}} => 400
  | refuses /updatedFields/a~1b invalid_characters, /updatedFields/long too_long, /updatedFields/no good invalid_characters"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The requests about the cards of a board: the parameters of their list, the property
/// values of a card, and its document.
#[tokio::test]
async fn the_requests_of_cards_list_everything_they_refuse() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let values = r#"{"fine": "text", "number": 7, "flag": true, "list": ["a", 1]}"#;
    steps.name("values", values);
    let many: Map<String, Value> = (0..150).map(|n| (format!("p{n:03}"), json!(n))).collect();
    steps.name("many", json!(many).to_string());
    // The icon and the board, or the missing `readAt`, with the values; a value the patch also
    // deletes is not looked at: it is gone, whatever it was. Of more refusals than an answer
    // lists the first hundred are listed, and the detail says so. A document that may not be
    // stored is told of by its first node that is refused.
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
GET {ws}/boards/{b}/cards?page=x&perPage=1.5 => 400 | /detail is "2 things of the request were refused"
  | /errors is [{"parameter": "page", "reason": "invalid"}, {"parameter": "perPage", "reason": "invalid"}]
POST {ws}/boards/{b}/cards {"title": "Card", "icon": "ab", "boardId": "another", "properties": {values}} => 400
  | refuses /icon invalid, /properties/flag invalid, /properties/list invalid, /properties/number invalid, /boardId invalid
POST {ws}/boards/{b}/cards {"title": "Card"} => 201 | c=/id
PATCH {ws}/cards/{c} {"icon": "ab", "body": {"type": "doc", "content": [{"type": "paragraph"}]},
  "updatedProperties": {values}, "deletedProperties": ["flag"]} => 400
  | refuses /readAt required, /icon invalid, /updatedProperties/list invalid, /updatedProperties/number invalid
PATCH {ws}/cards/{c} {"updatedProperties": {"flag": true}, "deletedProperties": ["flag"]} => 200
PATCH {ws}/cards/{c} {"updatedProperties": {many}} => 400 | /errors len 100
  | /detail is "150 members of the request were refused; the first 100 are listed"
POST {ws}/boards/{b}/cards {"title": "Card", "body": {"type": "doc", "content": [
  {"type": "paragraph"}, {"type": "table"}, {"type": "table"}]}} => 400 | at /body/content/1"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The opening of an upload and the change of the sharing of a board.
#[tokio::test]
async fn an_upload_and_the_sharing_list_everything_they_refuse() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let upload = th
        .client
        .request(Method::POST, &format!("{TEST_WS}/uploads"));
    let upload = upload.header("Tus-Resumable", "1.0.0");
    let refused = Client::send(upload.header("Upload-Length", "-1")).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_at(), "header Upload-Length");
    let mut steps = Steps::of(&th);
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
POST {ws}/containers/{b}/public-link {"token": "mine", "regenerate": "yes"} => 400
  | refuses /token invalid, /enabled required, /regenerate invalid"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The first user's name for the organization is its first workspace's too: where the
/// organization was given another workspace of that name before anybody signed up, it
/// is refused as taken, at the name, and nobody is made.
#[tokio::test]
async fn the_first_user_is_told_the_organizations_name_is_another_workspaces() {
    let th = Setup::native().start().await;
    let another = format!(
        "INSERT INTO workspaces (id, settings, created_at, updated_at, org_id, name) \
         SELECT '{}', '{{}}', {at}, {at}, org_id, 'Design' FROM workspaces \
         WHERE id = '{ROOT_WORKSPACE_ID}'",
        new_id(),
        at = time_sql(1)
    );
    let made = th.app.store().system().execute_unchecked(&another).await;
    made.expect("another workspace of the organization");
    let mut steps = Steps::asked_by(&th.anonymous());
    let asked = r#"
POST /register {"username": "first", "email": "first@sample.com", "password": "{password}",
  "organizationName": "Design"} => 409 | because workspace_name_taken | at /organizationName"#;
    steps.run(asked).await;
    let users = th.app.registered_user_count().await;
    assert_eq!(users.expect("user count"), 0, "nobody is made");
    let asked = r#"
POST /register {"username": "first", "email": "first@sample.com", "password": "{password}",
  "organizationName": "Design studio"} => 201"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A course schedule refusal sends typed reason codes (`out_of_range`, `too_long`,
/// `invalid`) with pointers and no prose `detail` on `errors` entries; the key of a property
/// is not echoed into the detail.
#[tokio::test]
async fn a_course_schedule_sends_typed_reason_codes_without_entry_prose() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.name("key", "p".repeat(300));
    let asked = r#"
POST {ws}/courses {"visibility": "open", "title": "Plan"} => 201 | c=/id
PUT {ws}/courses/{c}/schedule {"startDate": "2026-12-01", "targetDate": "2026-12-10", "studyDays": 0} => 400
  | /errors is [{"pointer": "/studyDays", "reason": "out_of_range"}]
PUT {ws}/courses/{c}/schedule {"startDate": "2020-01-01", "targetDate": "2035-01-01", "studyDays": 31} => 400
  | /errors is [{"pointer": "/targetDate", "reason": "too_long"}]
PUT {ws}/courses/{c}/schedule {"startDate": "2026-12-05", "targetDate": "2026-12-06", "studyDays": 31} => 400
  | /errors is [{"pointer": "/studyDays", "reason": "invalid"}]
POST {ws}/courses/{c}/units {"title": "U", "amount": 0} => 400
  | /errors is [{"pointer": "/amount", "reason": "out_of_range"}]
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
POST {ws}/boards/{b}/cards {"title": "Card", "properties": {"{key}": 7}} => 400
  | /errors is [{"pointer": "/properties/{key}", "reason": "invalid"}]"#;
    let refused: Value = steps.run(asked).await.value();
    assert_unechoed(&refused, steps.named("key"));
    th.teardown().await;
}

/// The detail of a refusal does not have `word`, which the client wrote.
#[track_caller]
fn assert_unechoed(refused: &Value, word: &str) {
    let detail = refused["detail"].as_str().unwrap_or_default();
    assert!(!detail.contains(word), "{word} is echoed: {refused}");
}

/// Card template default property mismatches (`InvalidTypedValue`, `ComputedValue`) land
/// on `/defaultProperties/<id>`, and relation links with unknown fields do not echo the
/// submitted field key in prose.
#[tokio::test]
async fn card_template_and_relation_link_refusals_use_pointers_without_echoing_keys() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Templates", "cardProperties": [
  {"id": "score", "name": "Score", "type": "number"}, {"id": "rel", "name": "Rel", "type": "relation"},
  {"id": "calc", "name": "Calc", "type": "formula", "formula": "1 + 1"}]} => 201 | b=/id"#;
    steps.run(asked).await;
    for (key, step) in [
        (
            "score",
            r#"POST {ws}/boards/{b}/card-templates {"name": "Daily", "defaultProperties": {"score": "not-a-number"}} => 400
  | /errors is [{"pointer": "/defaultProperties/score", "reason": "invalid"}]"#,
        ),
        (
            "calc",
            r#"POST {ws}/boards/{b}/card-templates {"name": "Daily", "defaultProperties": {"calc": "2"}} => 400
  | /errors is [{"pointer": "/defaultProperties/calc", "reason": "invalid"}]"#,
        ),
        (
            "clientUnknownRelationKey",
            r#"POST {ws}/boards/{b}/cards {"title": "Linked",
  "properties": {"rel": [{"card": "c1", "clientUnknownRelationKey": 1}]}} => 400
  | /errors is [{"pointer": "/properties/rel", "reason": "invalid"}]"#,
        ),
    ] {
        assert_unechoed(&steps.run(step).await.value(), key);
    }
    th.teardown().await;
}

/// Container title/description (create + patch), category name (create + patch), and card
/// property name (create + patch) refuse `N + 1` characters with 400 and accept `N`.
#[tokio::test]
async fn container_category_and_property_name_bounds_refuse_over_limit_with_400() {
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await.id;
    let mut steps = Steps::of(&th);
    for (name, one, limit) in [
        ("title", "가", CONTAINER_TITLE_MAX_CHARS),
        ("description", "한", CONTAINER_DESCRIPTION_MAX_CHARS),
        ("property", "속", PROPERTY_NAME_MAX_CHARS),
        ("category", "분", CATEGORY_NAME_MAX_CHARS),
    ] {
        steps.name(name, one.repeat(limit));
        steps.name(&format!("long-{name}"), one.repeat(limit + 1));
        steps.name(&format!("{name}-limit"), limit.to_string());
    }
    let categories = th
        .app
        .user_category_containers(&me, TEST_WORKSPACE_ID)
        .await;
    let categories = categories.expect("the categories").into_iter();
    let mut system =
        categories.filter(|entry| entry.category.category_type == CategoryType::System);
    let system = system.next().expect("default system category").category;
    steps.name("system", system.id);
    steps.name("system-name", json!(system.name).to_string());
    steps.name("me", me);
    // The name of the system's own category is not the user's to change: it is not read.
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "{long-title}"} => 400 | refuses /title too_long | /limit is {title-limit}
POST {ws}/boards {"visibility": "open", "title": "ok", "description": "{long-description}"} => 400
  | refuses /description too_long | /limit is {description-limit}
POST {ws}/boards {"visibility": "open", "title": "ok",
  "cardProperties": [{"id": "p1", "name": "{long-property}", "type": "text"}]} => 400
  | refuses /cardProperties/0/name too_long | /limit is {property-limit}
POST {ws}/boards {"visibility": "open", "title": "{title}", "description": "{description}",
  "cardProperties": [{"id": "p1", "name": "{property}", "type": "text"}]} => 201 | b=/id
PATCH {ws}/containers/{b} {"title": "{long-title}"} => 400 | refuses /title too_long | /limit is {title-limit}
PATCH {ws}/containers/{b} {"description": "{long-description}"} => 400
  | refuses /description too_long | /limit is {description-limit}
PATCH {ws}/containers/{b} {"updatedCardProperties": [{"id": "p2", "name": "{long-property}", "type": "text"}]} => 400
  | refuses /updatedCardProperties/0/name too_long | /limit is {property-limit}
POST {ws}/categories {"name": "{long-category}", "userId": "{me}", "workspaceId": "{workspace}"} => 400
  | refuses /name too_long
POST {ws}/categories {"name": "{category}", "userId": "{me}", "workspaceId": "{workspace}"} => 201 | c=/id
PATCH {ws}/categories/{c} {"name": "{long-category}"} => 400 | refuses /name too_long
PATCH {ws}/categories/{system} {"name": "{long-category}"} => 200 | /name is {system-name}
POST {ws}/containers/{b}/duplicate {} => 201 | copy=/containers/0/title"#;
    steps.run(asked).await;
    let copy = steps.named("copy");
    assert!(copy.chars().count() <= CONTAINER_TITLE_MAX_CHARS, "{copy}");
    assert!(copy.ends_with(" copy"), "{copy}");

    // The other side of a relation is named as the board it comes from, as far as a name goes.
    steps.name("source-title", "보".repeat(230));
    steps.name("clamped", "보".repeat(PROPERTY_NAME_MAX_CHARS));
    steps.name("ab", new_id());
    steps.name("ba", new_id());
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "{source-title}"} => 201 | source=/id
POST {ws}/boards {"visibility": "open", "title": "Target"} => 201 | target=/id
PATCH {ws}/containers/{source} {"updatedCardProperties": [{"id": "{ab}", "name": "Links", "type": "relation",
  "pairedBoardId": "{target}", "pairedPropertyId": "{ba}"}]} => 200
GET {ws}/containers/{target} => 200 | /cardProperties some {"id": "{ba}", "name": "{clamped}"}
PATCH {ws}/containers/{source} {"updatedCardProperties": [{"id": "{ab}", "name": "Links", "type": "relation",
  "pairedBoardId": "{target}", "pairedPropertyId": "{ba}"}], "pairedPropertyNames": {"{ab}": "{long-property}"}} => 400
  | refuses /pairedPropertyNames/{ab} too_long | /limit is {property-limit}
PATCH {ws}/containers/{source} {"pairedPropertyNames": {"a/b~c": "{long-property}"}} => 400
  | refuses /pairedPropertyNames/a~1b~0c too_long | /limit is {property-limit}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Deliverable 6 (`#394`/`#395`): invalid `groupValue` on `moveViewCards` points at
/// `/groupValue`, and `formula-preview` exceeding `MAX_COMPUTED_PROPERTIES` returns 400
/// with `reason = "too_many_computed_properties"` and `limit`.
#[tokio::test]
async fn card_moves_points_at_group_value_and_formula_preview_reports_computed_limit() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let formula = |i| json!({"id": format!("f{i}"), "name": format!("F{i}"), "type": "formula", "formula": "1"});
    let mut properties: Vec<Value> = (0..MAX_COMPUTED_PROPERTIES).map(formula).collect();
    let options = json!([{"id": "open", "label": "Open", "color": "default"}]);
    let status = json!({"id": "status", "name": "Status", "type": "select", "options": options});
    properties.push(status);
    steps.name("properties", json!(properties).to_string());
    steps.name("computed", MAX_COMPUTED_PROPERTIES.to_string());
    steps.name("title-limit", CONTAINER_TITLE_MAX_CHARS.to_string());
    steps.name("title", "복".repeat(CONTAINER_TITLE_MAX_CHARS));
    // The cap of a preview names no property, for it is not of one. A copy to a workspace
    // with a title of one character too many, or with a blank after it, is refused at it.
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Moves & Formulas", "cardProperties": {properties}} => 201 | b=/id
POST {ws}/boards/{b}/views {"title": "Kanban", "viewType": "board"} => 201 | v=/view/id
POST {ws}/boards/{b}/cards {"title": "Card 1"} => 201 | c=/id
POST {ws}/boards/{b}/views/{v}/card-moves {"cardIds": ["{c}"], "groupPropertyId": "status",
  "groupValue": {"not": "a select string"}} => 400 | refuses /groupValue invalid
POST {ws}/boards/{b}/formula-preview {"formula": "1 + 1"} => 400 | /reason is "too_many_computed_properties"
  | /limit is {computed} | lacks errors
POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{workspace}", "title": "{title}복"} => 400
  | refuses /title too_long | /limit is {title-limit}
POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{workspace}", "title": "{title} "} => 400
  | refuses /title too_long | /limit is {title-limit}"#;
    steps.run(asked).await;
    th.teardown().await;
}
