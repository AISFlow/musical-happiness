//! The MCP tools of what a workspace keeps beside its boards, wikis, courses and
//! journals: routines, goals, the reader and the catalogs. Each reads and writes what
//! the screen of the same name does, for a member of the workspace and nobody else.

use fvoci_model::catalog::Catalog;
use fvoci_model::goal::{GoalView, KeyResultView};
use fvoci_model::routine::RoutineView;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::expansion::{join_another_org, rpc_code};
use crate::api_tokens::agent_writing;
use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};
use crate::guests::guest_of_the_workspace;
use crate::mcp::{agent_of, call, called, refused};
use crate::own_space::own_workspace;
use crate::reader::with_a_site;

/// `more`, of the test workspace.
pub(super) fn here(more: &Value) -> Value {
    in_workspace(TEST_WORKSPACE_ID, more)
}

pub(super) fn in_workspace(workspace_id: &str, more: &Value) -> Value {
    let mut arguments = json!({"workspaceId": workspace_id});
    arguments
        .as_object_mut()
        .expect("an object")
        .extend(more.as_object().expect("an object").clone());
    arguments
}

/// Runs `statement` on the server's database, past the server: rows there are too many
/// of to ask it for one at a time.
pub(super) async fn seed(ts: &TestServer, statement: &str) {
    let done = ts.app.store().system().execute_unchecked(statement).await;
    done.unwrap_or_else(|error| panic!("{statement}: {error}"));
}

/// What `member` says of each of the list `list` of `answer`.
pub(super) fn each<'a>(answer: &'a Value, list: &str, member: &str) -> Vec<&'a Value> {
    answer[list]
        .as_array()
        .unwrap_or_else(|| panic!("{list} in {answer}"))
        .iter()
        .map(|item| &item[member])
        .collect()
}

pub(super) async fn a_routine(client: &Client, body: &Value) -> RoutineView {
    client
        .post(&format!("{TEST_WS}/routines"), body)
        .await
        .created_json()
}

#[tokio::test]
async fn a_routine_is_listed_and_a_day_of_it_written_and_taken_away() {
    let ts = Setup::native().start().await.init_basic().await;
    let run = a_routine(&ts.client, &json!({"title": "Run", "kind": "check"})).await;
    let water = a_routine(
        &ts.client,
        &json!({"title": "Water", "kind": "metric", "unit": "ml", "targetValue": 2000}),
    )
    .await;
    let agent = agent_writing(&ts, &ts.client).await;

    let listed = called(&agent, "list_routines", &here(&json!({}))).await;
    let titles = each(&listed, "routines", "title");
    assert!(
        titles.contains(&&json!("Run")) && titles.contains(&&json!("Water")),
        "{listed}"
    );
    assert_eq!(listed["shared"], true, "{listed}");
    let today = listed["today"].as_str().expect("today").to_owned();

    // A check needs no value; a metric is asked for its own.
    let day = |routine: &RoutineView, more: Value| {
        in_workspace(
            TEST_WORKSPACE_ID,
            &in_workspace_day(&routine.id, &today, &more),
        )
    };
    let done = called(&agent, "log_routine", &day(&run, json!({"note": "5 km"}))).await;
    assert_eq!(
        (&done["logs"][0]["value"], &done["logs"][0]["note"]),
        (&json!(1.0), &json!("5 km")),
        "{done}"
    );
    assert_eq!(
        rpc_code(&agent, "log_routine", &day(&water, json!({}))).await,
        -32602
    );
    called(&agent, "log_routine", &day(&water, json!({"value": 1500}))).await;

    // The days are the caller's own: another member is not shown them.
    let other = agent_writing(&ts, &ts.client2).await;
    let theirs = called(&other, "list_routines", &here(&json!({}))).await;
    assert!(!theirs.to_string().contains("5 km"), "{theirs}");

    // Said again, a done day stays done; 0 takes it away.
    called(&agent, "log_routine", &day(&run, json!({}))).await;
    let listed = called(&agent, "list_routines", &here(&json!({"days": 1}))).await;
    assert_eq!(listed["logsFrom"], today.as_str(), "{listed}");
    let logs_of = |listed: &Value, id: &str| -> Value {
        listed["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .find(|routine| routine["id"] == id)
            .expect("the routine")["logs"]
            .clone()
    };
    assert_eq!(logs_of(&listed, &run.id)[0]["note"], "5 km", "{listed}");
    called(&agent, "log_routine", &day(&run, json!({"value": 0}))).await;
    let listed = called(&agent, "list_routines", &here(&json!({}))).await;
    assert_eq!(logs_of(&listed, &run.id), json!([]), "{listed}");

    let before = fvoci_model::add_days(&today, -14).expect("a day");
    for (status, id, date, value) in [
        (400, run.id.as_str(), before.as_str(), 1),
        (400, run.id.as_str(), "2026-02-30", 1),
        (400, run.id.as_str(), today.as_str(), 2),
        (404, UNKNOWN_ID, today.as_str(), 1),
        (404, "no-id", today.as_str(), 1),
    ] {
        let wrong = here(&json!({"routineId": id, "date": date, "value": value}));
        let problem = refused(&agent, "log_routine", &wrong).await;
        assert_eq!(problem["status"], status, "{wrong}: {problem}");
    }
    let wide = here(&json!({"days": 91}));
    assert_eq!(rpc_code(&agent, "list_routines", &wide).await, -32602);
    ts.teardown().await;
}

/// The day `date` of the routine `id`, with `more`.
fn in_workspace_day(id: &str, date: &str, more: &Value) -> Value {
    let mut arguments = json!({"routineId": id, "date": date});
    arguments
        .as_object_mut()
        .expect("an object")
        .extend(more.as_object().expect("an object").clone());
    arguments
}

/// A goal of the first user with a key result set by hand, 4 of 10.
pub(super) async fn a_goal(ts: &TestServer) -> (String, String) {
    let goal: GoalView = ts
        .client
        .post(
            &format!("{TEST_WS}/goals"),
            &json!({"title": "Ship the beta", "periodLabel": "2026 Q4"}),
        )
        .await
        .created_json();
    let id = goal.goal.id;
    let result: KeyResultView = ts
        .client
        .post(
            &format!("{TEST_WS}/goals/{id}/key-results"),
            &json!({"title": "Pages", "targetValue": 10, "currentValue": 4}),
        )
        .await
        .created_json();
    (id, result.id)
}

#[tokio::test]
async fn a_goal_is_listed_and_checked_in_on_with_a_key_result_set_first() {
    let ts = Setup::native().start().await.init_basic().await;
    let (goal, result) = a_goal(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;

    let filter = json!({"period": "2026 Q4", "query": "beta"});
    let listed = called(&agent, "list_goals", &here(&filter)).await;
    let row = &listed["goals"][0];
    assert_eq!(
        (&row["goal"]["id"], &row["progressPercent"]),
        (&json!(goal), &json!(40)),
        "{listed}"
    );
    assert_eq!(row["keyResults"][0]["id"], result.as_str(), "{listed}");
    let none = called(&agent, "list_goals", &here(&json!({"query": "nothing"}))).await;
    assert_eq!(none["goals"], json!([]), "{none}");

    let checkin = json!({
        "goalId": goal, "status": "at_risk", "progressNote": "Half way",
        "blockersNote": "Review", "nextFocusNote": "Docs",
        "keyResultId": result, "currentValue": 5,
    });
    let posted = called(&agent, "record_goal_checkin", &here(&checkin)).await;
    assert_eq!(posted["checkin"]["progressPercent"], 50, "{posted}");
    assert_eq!(posted["goal"]["goal"]["status"], "at_risk", "{posted}");
    let listed = called(&agent, "list_goals", &here(&json!({"status": "at_risk"}))).await;
    let latest = &listed["goals"][0]["latestCheckin"];
    assert_eq!(latest["blockersNote"], "Review", "{listed}");
    assert_eq!(listed["textTruncated"], false, "{listed}");

    let unpaired = here(&json!({"goalId": goal, "status": "on_track", "keyResultId": result}));
    assert_eq!(
        rpc_code(&agent, "record_goal_checkin", &unpaired).await,
        -32602
    );
    let unnamed = here(&json!({"goalId": goal, "status": "sideways"}));
    assert_eq!(
        rpc_code(&agent, "record_goal_checkin", &unnamed).await,
        -32602
    );
    for nowhere in [
        json!({"goalId": UNKNOWN_ID, "status": "on_track"}),
        json!({"goalId": "no-id", "status": "on_track"}),
        json!({"goalId": goal, "status": "on_track", "keyResultId": UNKNOWN_ID, "currentValue": 1}),
        json!({"goalId": goal, "status": "on_track", "keyResultId": "no-id", "currentValue": 1}),
    ] {
        let problem = refused(&agent, "record_goal_checkin", &here(&nowhere)).await;
        assert_eq!(problem["status"], 404, "{nowhere}: {problem}");
    }

    // A dropped goal takes no check-in, and its key result is not set for one.
    ts.client
        .patch(
            &format!("{TEST_WS}/goals/{goal}"),
            &json!({"status": "dropped"}),
        )
        .await
        .check_ok();
    let late = here(&json!({"goalId": goal, "status": "on_track",
                            "keyResultId": result, "currentValue": 9}));
    let problem = refused(&agent, "record_goal_checkin", &late).await;
    assert_eq!(problem["status"], 400, "{problem}");
    let listed = called(&agent, "list_goals", &here(&json!({"status": "dropped"}))).await;
    assert_eq!(
        listed["goals"][0]["keyResults"][0]["currentValue"], 5.0,
        "{listed}"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn a_page_is_clipped_once_and_listed_with_what_was_marked_in_it() {
    let (ts, site) = with_a_site().await;
    let agent = agent_writing(&ts, &ts.client).await;
    let url = site.at("/article/calm");
    let clip = here(&json!({"url": url, "tags": ["slow"]}));
    let clipped = called(&agent, "clip_reader_url", &clip).await;
    assert_eq!(clipped["created"], true, "{clipped}");
    assert!(
        clipped["item"].get("contentMarkdown").is_none(),
        "{clipped}"
    );
    assert_eq!(clipped["item"]["tags"], json!(["slow"]), "{clipped}");
    let id = clipped["item"]["id"].as_str().expect("an item").to_owned();
    let again = called(&agent, "clip_reader_url", &clip).await;
    assert_eq!(
        (&again["created"], &again["item"]["id"]),
        (&json!(false), &json!(id)),
        "{again}"
    );

    let item = format!("{TEST_WS}/reader/items/{id}");
    ts.client
        .post(
            &format!("{item}/highlights"),
            &json!({"quoteText": "A calm paragraph", "note": "worth it",
                    "startOffset": 0, "endOffset": 16}),
        )
        .await
        .check_created();
    let listed = called(
        &agent,
        "list_reader_items",
        &here(&json!({"status": "unread", "query": "calm"})),
    )
    .await;
    assert_eq!(each(&listed, "items", "id"), [&json!(id)], "{listed}");
    let highlight = &listed["items"][0]["highlights"][0];
    assert_eq!(
        (&highlight["quoteText"], &highlight["note"]),
        (&json!("A calm paragraph"), &json!("worth it")),
        "{listed}"
    );

    ts.client
        .patch(&item, &json!({"isStarred": true, "isArchived": true}))
        .await
        .check_ok();
    for (filter, found) in [
        (json!({}), 1),
        (json!({"status": "archived"}), 1),
        (json!({"starred": true}), 1),
        (json!({"status": "unread"}), 0),
        (json!({"status": "unread", "starred": true}), 0),
        (json!({"query": "nowhere"}), 0),
    ] {
        let listed = called(&agent, "list_reader_items", &here(&filter)).await;
        assert_eq!(each(&listed, "items", "id").len(), found, "{filter}");
    }
    let long = here(&json!({"query": "a b c d e f g h i"}));
    let problem = refused(&agent, "list_reader_items", &long).await;
    assert_eq!(problem["status"], 400, "{problem}");
    for wrong in [
        json!({"status": "archived", "starred": true}),
        json!({"feedId": "no-id"}),
        json!({"cursor": "nope"}),
        json!({"limit": 51}),
        json!({"status": "deleted"}),
    ] {
        assert_eq!(
            rpc_code(&agent, "list_reader_items", &here(&wrong)).await,
            -32602,
            "{wrong}"
        );
    }
    ts.teardown().await;
}

#[tokio::test]
async fn an_address_that_is_not_public_is_refused_an_agent_before_anything_is_sent() {
    let site = crate::fake_web::FakeWeb::start().await;
    let ts = Setup::native().start().await.init_basic().await;
    let agent = agent_writing(&ts, &ts.client).await;
    for url in [
        site.at("/article/loopback"),
        "https://localhost/".to_owned(),
        "http://10.0.0.1/".to_owned(),
        "https://169.254.169.254/latest/meta-data/".to_owned(),
        "https://[::ffff:127.0.0.1]/".to_owned(),
        "https://user:secret@example.com/".to_owned(),
        "file:///etc/passwd".to_owned(),
    ] {
        let problem = refused(&agent, "clip_reader_url", &here(&json!({"url": url}))).await;
        assert_eq!(problem["status"], 400, "{url}: {problem}");
        assert_eq!(problem["reason"], "reader_url_refused", "{url}: {problem}");
    }
    assert!(site.asked().is_empty(), "{:?}", site.asked());
    let listed = called(&agent, "list_reader_items", &here(&json!({}))).await;
    assert_eq!(listed["items"], json!([]), "nothing was kept: {listed}");
    ts.teardown().await;
}

pub(super) async fn a_collection(client: &Client, title: &str, category: &str) -> String {
    let made: Catalog = client
        .post(
            &format!("{TEST_WS}/catalogs"),
            &json!({"title": title, "category": category}),
        )
        .await
        .created_json();
    made.id
}

#[tokio::test]
async fn a_catalog_entry_is_recorded_changed_and_found_by_its_collection_and_stars() {
    let ts = Setup::native().start().await.init_basic().await;
    let cafes = a_collection(&ts.client, "Cafés", "cafe_drink").await;
    let bars = a_collection(&ts.client, "Bars", "cafe_drink").await;
    let books = a_collection(&ts.client, "Books", "book").await;
    let agent = agent_writing(&ts, &ts.client).await;
    let onion = json!({
        "collectionId": cafes, "title": "Onion", "category": "cafe_drink", "rating": 4.5,
        "memo": "Pandoro", "visitedDate": "2026-03-04", "locationText": "37.5776, 126.9866",
    });
    let saved = called(&agent, "save_catalog_entry", &here(&onion)).await;
    assert_eq!(
        (&saved["rating"], &saved["memo"], &saved["visitedDate"]),
        (&json!(4.5), &json!("Pandoro"), &json!("2026-03-04")),
        "{saved}"
    );
    assert_eq!(saved["location"]["lat"], 37.5776, "{saved}");
    for (collection, title, rating, date) in [
        (&bars, "Zest", 4.0, "2026-05-01"),
        (&cafes, "Fuglen", 3.0, "2025-11-20"),
        (&books, "Dune", 5.0, "2026-06-01"),
    ] {
        let entry = json!({"collectionId": collection, "title": title, "rating": rating,
                           "visitedDate": date});
        called(&agent, "save_catalog_entry", &here(&entry)).await;
    }
    let change = json!({"collectionId": cafes, "entryId": saved["id"], "rating": 5,
                        "locationText": ""});
    let changed = called(&agent, "save_catalog_entry", &here(&change)).await;
    assert_eq!(
        (&changed["rating"], &changed["memo"], &changed["location"]),
        (&json!(5.0), &json!("Pandoro"), &Value::Null),
        "{changed}"
    );

    for (filter, titles) in [
        (json!({}), vec!["Dune", "Zest", "Onion", "Fuglen"]),
        (json!({"collectionId": cafes}), vec!["Onion", "Fuglen"]),
        (
            json!({"category": "cafe_drink"}),
            vec!["Zest", "Onion", "Fuglen"],
        ),
        (
            json!({"category": "cafe_drink", "minRating": 4.5}),
            vec!["Onion"],
        ),
        (json!({"category": "book", "collectionId": cafes}), vec![]),
        (json!({"category": "film"}), vec![]),
        (json!({"query": "zest"}), vec!["Zest"]),
    ] {
        let listed = called(&agent, "list_catalog_entries", &here(&filter)).await;
        assert_eq!(each(&listed, "entries", "title"), titles, "{filter}");
    }
    check_pages_of_a_category(&agent).await;
    check_entries_refused(&agent, &cafes, &books, &saved["id"]).await;
    ts.teardown().await;
}

/// The pages of the entries of a category hold those of all of its collections, each
/// once and in one order.
async fn check_pages_of_a_category(agent: &Client) {
    let mut titles = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..3 {
        let mut page = json!({"category": "cafe_drink", "limit": 1});
        if !cursor.is_null() {
            page["cursor"] = cursor;
        }
        let listed = called(agent, "list_catalog_entries", &here(&page)).await;
        titles.extend(
            each(&listed, "entries", "title")
                .into_iter()
                .cloned()
                .collect::<Vec<_>>(),
        );
        cursor = listed["nextCursor"].clone();
    }
    assert_eq!(titles, ["Zest", "Onion", "Fuglen"], "each once, in order");
    assert!(cursor.is_null(), "no page after the last: {cursor}");
}

async fn check_entries_refused(agent: &Client, cafes: &str, books: &str, id: &Value) {
    for wrong in [
        json!({"collectionId": cafes, "title": "Half", "rating": 4.3}),
        json!({"collectionId": cafes, "title": "None", "rating": 0}),
        json!({"collectionId": cafes, "title": "Six", "rating": 5.5}),
        json!({"collectionId": cafes, "entryId": id}),
    ] {
        let code = rpc_code(agent, "save_catalog_entry", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    for (status, refusal) in [
        (400, json!({"collectionId": cafes})),
        (
            400,
            json!({"collectionId": cafes, "title": "x", "category": "book"}),
        ),
        (
            400,
            json!({"collectionId": cafes, "title": "x", "locationText": "Somewhere"}),
        ),
        (
            400,
            json!({"collectionId": cafes, "title": "x", "visitedDate": "2026-02-30"}),
        ),
        (404, json!({"collectionId": UNKNOWN_ID, "title": "x"})),
        (404, json!({"collectionId": "no-id", "title": "x"})),
        (
            404,
            json!({"collectionId": books, "entryId": id, "title": "x"}),
        ),
        (
            404,
            json!({"collectionId": cafes, "entryId": "no-id", "title": "x"}),
        ),
    ] {
        let problem = refused(agent, "save_catalog_entry", &here(&refusal)).await;
        assert_eq!(problem["status"], status, "{refusal}: {problem}");
    }
}

/// A call of every one of these tools in `workspace_id`, whose arguments would do.
fn calls_in(workspace_id: &str) -> Vec<(&'static str, Value)> {
    [
        ("list_routines", json!({})),
        (
            "log_routine",
            json!({"routineId": UNKNOWN_ID, "date": "2026-07-10", "value": 1}),
        ),
        ("list_goals", json!({})),
        (
            "record_goal_checkin",
            json!({"goalId": UNKNOWN_ID, "status": "on_track"}),
        ),
        ("list_catalog_entries", json!({})),
        (
            "save_catalog_entry",
            json!({"collectionId": UNKNOWN_ID, "title": "in"}),
        ),
        ("list_reader_items", json!({})),
        ("clip_reader_url", json!({"url": "https://127.0.0.1/"})),
    ]
    .into_iter()
    .map(|(tool, more)| (tool, in_workspace(workspace_id, &more)))
    .collect()
}

#[tokio::test]
async fn the_tools_are_for_a_member_of_a_workspace_the_token_was_given() {
    let ts = Setup::native().start().await.init_basic().await;
    let theirs = join_another_org(&ts).await;
    let own = own_workspace(&ts.client).await.id;
    let agent = agent_writing(&ts, &ts.client).await;
    let guest = agent_writing(&ts, &ts.client2).await;
    called(&guest, "list_goals", &here(&json!({}))).await;
    guest_of_the_workspace(&ts).await;
    for (client, workspace) in [
        (&agent, theirs.as_str()),
        (&agent, ROOT_WORKSPACE_ID),
        (&agent, own.as_str()),
        (&agent, UNKNOWN_ID),
        (&guest, TEST_WORKSPACE_ID),
    ] {
        for (tool, arguments) in calls_in(workspace) {
            let problem = refused(client, tool, &arguments).await;
            assert_eq!(problem["status"], 404, "{tool} in {workspace}: {problem}");
        }
    }
    let trips = in_workspace(TEST_WORKSPACE_ID, &json!({}));
    let problem = refused(&guest, "list_trips", &trips).await;
    assert_eq!(problem["status"], 404, "{problem}");

    // A token that reads is shown the lists and refused every write, whatever it says.
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    for (tool, arguments) in calls_in(TEST_WORKSPACE_ID) {
        let answer = call(&reader, tool, &arguments).await;
        let writes = !tool.starts_with("list_");
        assert_eq!(answer["isError"], writes, "{tool}: {answer}");
        if writes {
            let problem = refused(&reader, tool, &arguments).await;
            assert_eq!(problem["reason"], "token_scope_insufficient", "{tool}");
        }
    }
    ts.teardown().await;
}

/// A user's own space has routines, goals and collections, and no reader: nothing of it
/// is asked for outside.
#[tokio::test]
async fn an_own_space_has_all_but_the_reader() {
    let ts = Setup::native().start().await.init_basic().await;
    let own = own_workspace(&ts.client).await.id;
    let issued = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({"name": "agent", "scope": "write", "allowPersonalSpace": true,
                    "password": PASSWORD}),
        )
        .await;
    issued.check_status(StatusCode::CREATED);
    let token = issued.value()["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    let agent = ts.client_with_token(&token);
    let listed = called(&agent, "list_routines", &in_workspace(&own, &json!({}))).await;
    assert_eq!(listed["shared"], false, "{listed}");
    called(&agent, "list_goals", &in_workspace(&own, &json!({}))).await;
    called(
        &agent,
        "list_catalog_entries",
        &in_workspace(&own, &json!({})),
    )
    .await;
    for (tool, arguments) in calls_in(&own) {
        if tool.contains("reader") {
            let problem = refused(&agent, tool, &arguments).await;
            assert_eq!(problem["status"], 404, "{tool}: {problem}");
        }
    }
    ts.teardown().await;
}
