//! What the MCP tools of routines, goals, the reader and the catalogs leave out and
//! refuse: the days that were asked for and no others, the text past what an answer
//! holds, a search too long to be told apart, a feed of nobody here, and what is
//! written all together or not at all.

use fvoci_model::ContainerVisibility;
use fvoci_model::catalog::{Catalog, CatalogEntry};
use fvoci_model::goal::{GoalView, KeyResultView};
use fvoci_model::routine::RoutineView;
use serde_json::{Value, json};

use super::expansion::{join_another_org, rpc_code};
use super::records::{a_collection, a_goal, a_routine, each, here, in_workspace, seed};
use crate::api_tokens::agent_writing;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};

/// The text one answer holds.
const TEXT_BYTES: usize = 32 * 1024;

/// The argument `problem` refuses first.
fn refused_at(problem: &Value) -> &str {
    problem["errors"][0]["pointer"]
        .as_str()
        .unwrap_or_else(|| panic!("a pointer in {problem}"))
}

#[tokio::test]
async fn a_routine_gives_the_days_asked_for_and_says_which_notes_did_not_fit() {
    let ts = Setup::native().start().await.init_basic().await;
    let run = a_routine(&ts.client, &json!({"title": "Run", "kind": "check"})).await;
    let old = a_routine(&ts.client, &json!({"title": "Old", "kind": "check"})).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let listed = called(&agent, "list_routines", &here(&json!({}))).await;
    let today = listed["today"].as_str().expect("today").to_owned();
    // A hundred days in a row, each with 840 bytes of note.
    let note = "가".repeat(280);
    seed(
        &ts,
        &format!(
            "INSERT INTO routine_logs (org_id, routine_id, workspace_id, user_id, log_date, value, \
         note, updated_at) SELECT r.org_id, r.id, r.workspace_id, r.created_by, \
         to_char('{today}'::date - n, 'YYYY-MM-DD'), 1, '{note}', now() \
         FROM routines r, generate_series(0, 99) n WHERE r.id = '{}'",
            run.id
        ),
    )
    .await;
    let read = async |days: u32| {
        let answer = called(&agent, "list_routines", &here(&json!({"days": days}))).await;
        let routine = answer["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .find(|routine| routine["id"] == run.id.as_str())
            .expect("the routine")
            .clone();
        (answer, routine)
    };

    let (few, routine) = read(10).await;
    let first = fvoci_model::add_days(&today, -9).expect("a day");
    let logs = routine["logs"].as_array().expect("logs");
    assert_eq!((logs.len(), &few["logsFrom"]), (10, &json!(first)));
    assert_eq!(logs[0]["date"], first.as_str(), "{routine}");
    assert_eq!(few["logsTruncated"], false);
    assert!(logs.iter().all(|log| log["note"] == note.as_str()));

    let (many, whole) = read(90).await;
    let logs = whole["logs"].as_array().expect("logs");
    assert_eq!(logs.len(), 90);
    assert_eq!(many["logsTruncated"], true);
    let notes: Vec<&str> = logs
        .iter()
        .map(|log| log["note"].as_str().expect("a note"))
        .collect();
    let given: usize = notes.iter().map(|note| note.len()).sum();
    let of_today = whole["todayLog"]["note"].as_str().expect("today's note");
    assert!(given + of_today.len() <= TEXT_BYTES, "{given} bytes");
    assert_eq!((of_today, notes[89]), (note.as_str(), note.as_str()));
    assert_eq!(notes[0], "", "the oldest are cut first");
    // The streak is of the weeks before today, however few days are asked for.
    assert!(whole["currentWeeklyStreak"].as_u64() > Some(10), "{whole}");
    assert_eq!(whole["currentWeeklyStreak"], routine["currentWeeklyStreak"]);

    check_an_archived_routine(&ts, &old).await;
    ts.teardown().await;
}

/// An archived routine is listed if asked for, and takes no day.
async fn check_an_archived_routine(ts: &TestServer, routine: &RoutineView) {
    ts.client
        .patch(
            &format!("{TEST_WS}/routines/{}", routine.id),
            &json!({"archived": true}),
        )
        .await
        .check_ok();
    let agent = agent_writing(ts, &ts.client).await;
    let listed = called(&agent, "list_routines", &here(&json!({}))).await;
    let shown = each(&listed, "routines", "id").contains(&&json!(routine.id));
    assert!(!shown, "nobody asked for it: {listed}");
    let all = here(&json!({"includeArchived": true}));
    let all = called(&agent, "list_routines", &all).await;
    let shown = each(&all, "routines", "id").contains(&&json!(routine.id));
    assert!(shown, "asked for: {all}");
    let day = here(&json!({"routineId": routine.id, "date": listed["today"]}));
    let problem = refused(&agent, "log_routine", &day).await;
    assert_eq!(problem["status"], 404, "{problem}");
}

#[tokio::test]
async fn a_day_out_of_reach_is_refused_by_the_name_the_tool_gives_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let run = a_routine(&ts.client, &json!({"title": "Run", "kind": "check"})).await;
    let agent = agent_writing(&ts, &ts.client).await;
    for date in ["2020-01-01", "2026-02-30", "soon"] {
        let day = here(&json!({"routineId": run.id, "date": date}));
        let problem = refused(&agent, "log_routine", &day).await;
        assert_eq!(problem["status"], 400, "{date}: {problem}");
        assert_eq!(refused_at(&problem), "/date", "{problem}");
        assert!(!problem.to_string().contains("logDate"), "{problem}");
    }
    // The route's own parameter keeps its name.
    let route = format!("{TEST_WS}/routines/{}/logs/2020-01-01", run.id);
    let answer = ts.client.put(&route, &json!({"value": 1})).await;
    answer.check_bad_request();
    assert_eq!(answer.value()["errors"][0]["parameter"], "logDate");
    ts.teardown().await;
}

#[tokio::test]
async fn a_check_in_that_is_refused_sets_no_key_result() {
    let ts = Setup::native().start().await.init_basic().await;
    let (goal, result) = a_goal(&ts).await;
    seed(
        &ts,
        &format!(
            "INSERT INTO goal_checkins (id, org_id, workspace_id, goal_id, author_id, status, \
         progress_percent, created_at) SELECT gen_random_uuid(), org_id, workspace_id, id, \
         created_by, 'on_track', 40, now() - n * interval '1 hour' \
         FROM goals, generate_series(1, 1040) n WHERE id = '{goal}'"
        ),
    )
    .await;
    let agent = agent_writing(&ts, &ts.client).await;
    let checkin = here(&json!({"goalId": goal, "status": "at_risk",
                               "keyResultId": result, "currentValue": 9}));
    let problem = refused(&agent, "record_goal_checkin", &checkin).await;
    assert_eq!(problem["status"], 400, "{problem}");
    assert!(problem.get("written").is_none(), "{problem}");
    let read = async || {
        let listed = called(&agent, "list_goals", &here(&json!({}))).await;
        listed["goals"][0].clone()
    };
    let kept = read().await;
    assert_eq!(
        (
            &kept["keyResults"][0]["currentValue"],
            &kept["goal"]["status"]
        ),
        (&json!(4.0), &json!("on_track")),
        "{kept}"
    );

    // With room for one more, both are written.
    seed(
        &ts,
        &format!(
            "DELETE FROM goal_checkins WHERE id = \
         (SELECT id FROM goal_checkins WHERE goal_id = '{goal}' ORDER BY created_at LIMIT 1)"
        ),
    )
    .await;
    let posted = called(&agent, "record_goal_checkin", &checkin).await;
    assert_eq!(posted["checkin"]["progressPercent"], 90, "{posted}");
    assert_eq!(read().await["keyResults"][0]["currentValue"], 9.0);
    ts.teardown().await;
}

/// A key result read from a board is not set by hand: neither it nor the check-in that
/// was to set it is written.
#[tokio::test]
async fn a_key_result_read_from_a_board_is_not_set_by_a_check_in() {
    let ts = Setup::native().start().await.init_basic().await;
    let (goal, _) = a_goal(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let results = format!("{TEST_WS}/goals/{goal}/key-results");
    let live: KeyResultView = ts
        .client
        .post(
            &results,
            &json!({"title": "Cards done", "targetValue": 4,
                    "sourceKind": "board_cards_done", "sourceContainerId": board.id}),
        )
        .await
        .created_json();
    let by_hand = ts
        .client
        .patch(
            &format!("{results}/{}", live.id),
            &json!({"currentValue": 3}),
        )
        .await;
    by_hand.check_bad_request();
    let agent = agent_writing(&ts, &ts.client).await;
    let checkin = here(&json!({"goalId": goal, "status": "at_risk",
                               "keyResultId": live.id, "currentValue": 3}));
    let problem = refused(&agent, "record_goal_checkin", &checkin).await;
    assert_eq!(problem["status"], 400, "{problem}");
    assert_eq!(
        problem["errors"],
        by_hand.value()["errors"],
        "as the route says it"
    );
    let listed = called(&agent, "list_goals", &here(&json!({}))).await;
    let kept = &listed["goals"][0];
    assert_eq!(
        (&kept["goal"]["status"], &kept["latestCheckin"]),
        (&json!("on_track"), &Value::Null),
        "{kept}"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn goals_say_that_their_text_did_not_fit() {
    let ts = Setup::native().start().await.init_basic().await;
    let agent = agent_writing(&ts, &ts.client).await;
    for title in ["First", "Second", "Third"] {
        let description = "가".repeat(4000);
        let goal: GoalView = ts
            .client
            .post(
                &format!("{TEST_WS}/goals"),
                &json!({"title": title, "description": description}),
            )
            .await
            .created_json();
        let _: KeyResultView = ts
            .client
            .post(
                &format!("{TEST_WS}/goals/{}/key-results", goal.goal.id),
                &json!({"title": "Pages", "targetValue": 10}),
            )
            .await
            .created_json();
        let listed = called(&agent, "list_goals", &here(&json!({}))).await;
        // Two of 12,000 bytes fit; three do not.
        assert_eq!(listed["textTruncated"], title == "Third", "{title}");
        let given: usize = listed["goals"]
            .as_array()
            .expect("goals")
            .iter()
            .map(|goal| goal["goal"]["description"].as_str().map_or(0, str::len))
            .sum();
        assert!(given <= TEXT_BYTES, "{given} bytes");
    }
    ts.teardown().await;
}

/// Puts the item `name` in the reader of the test workspace past the server, with
/// `highlights` passages, each its number and `quote`.
async fn an_item(ts: &TestServer, name: &str, highlights: u32, quote: &str) {
    seed(
        ts,
        &format!(
            "WITH item AS (INSERT INTO reader_items (id, org_id, workspace_id, saved_by, \
         source_kind, url, title, content_markdown, created_at, updated_at) \
         SELECT gen_random_uuid(), org_id, id, (SELECT id FROM users ORDER BY created_at \
         LIMIT 1), 'clip', 'https://example.com/{name}', '{name}', 'The whole article', \
         now(), now() FROM workspaces WHERE id = '{TEST_WORKSPACE_ID}' \
         RETURNING id, org_id, workspace_id, saved_by) \
         INSERT INTO reader_highlights (id, org_id, workspace_id, item_id, created_by, \
         quote_text, start_offset, end_offset, created_at, updated_at) \
         SELECT gen_random_uuid(), org_id, workspace_id, id, saved_by, n || '{quote}', n, \
         n + 1, now(), now() FROM item, generate_series(1, {highlights}) n"
        ),
    )
    .await;
}

#[tokio::test]
async fn the_passages_of_a_page_of_items_are_bounded_and_said_to_be() {
    let ts = Setup::native().start().await.init_basic().await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let list = async |more: Value| called(&agent, "list_reader_items", &here(&more)).await;
    let marked = |listed: &Value| -> usize {
        listed["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["highlights"].as_array().map_or(0, Vec::len))
            .sum()
    };
    an_item(&ts, "plain", 0, "").await;
    an_item(&ts, "short", 3, " a passage").await;
    let listed = list(json!({})).await;
    assert_eq!(
        (marked(&listed), &listed["highlightsTruncated"]),
        (3, &json!(false)),
        "{listed}"
    );
    let short = &listed["items"][0];
    assert_eq!(short["title"], "short", "{listed}");
    let quotes: Vec<_> = short["highlights"]
        .as_array()
        .expect("highlights")
        .iter()
        .map(|highlight| highlight["quoteText"].clone())
        .collect();
    assert_eq!(
        quotes,
        ["1 a passage", "2 a passage", "3 a passage"],
        "in the order of the text"
    );
    assert!(!listed.to_string().contains("The whole article"));

    // Twelve thousand bytes a passage: the third is cut and the fourth left out.
    an_item(&ts, "long", 4, &"가".repeat(3999)).await;
    let listed = list(json!({"limit": 1})).await;
    let highlights = listed["items"][0]["highlights"].as_array().expect("some");
    let lengths: Vec<usize> = highlights
        .iter()
        .map(|highlight| highlight["quoteText"].as_str().expect("a quote").len())
        .collect();
    assert_eq!(listed["highlightsTruncated"], true);
    assert_eq!(lengths[..2], [11_998, 11_998], "whole ones first");
    let given: usize = lengths.iter().sum();
    assert!(
        (TEXT_BYTES - 3..=TEXT_BYTES).contains(&given),
        "{given} bytes"
    );
    assert_eq!(lengths.len(), 3);

    // Five hundred passages an answer, however short.
    an_item(&ts, "dense", 501, "").await;
    let listed = list(json!({"limit": 1})).await;
    assert_eq!(
        (marked(&listed), &listed["highlightsTruncated"]),
        (500, &json!(true))
    );
    ts.teardown().await;
}

#[tokio::test]
async fn items_are_asked_for_of_a_feed_of_the_workspace_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let theirs = join_another_org(&ts).await;
    let feed = async |workspace: &str| {
        let id = fvoci_model::new_id();
        seed(
            &ts,
            &format!(
                "INSERT INTO reader_feeds (id, org_id, workspace_id, feed_url, created_at, \
             updated_at) SELECT '{id}', org_id, id, 'https://example.com/{id}', now(), now() \
             FROM workspaces WHERE id = '{workspace}'"
            ),
        )
        .await;
        id
    };
    let (empty, foreign) = (feed(TEST_WORKSPACE_ID).await, feed(&theirs).await);
    let agent = agent_writing(&ts, &ts.client).await;
    let listed = called(
        &agent,
        "list_reader_items",
        &here(&json!({"feedId": empty})),
    )
    .await;
    assert_eq!(listed["items"], json!([]), "a feed with nothing in it");
    for feed in [foreign.as_str(), UNKNOWN_ID] {
        let asked = here(&json!({"feedId": feed}));
        let problem = refused(&agent, "list_reader_items", &asked).await;
        assert_eq!(problem["status"], 404, "{feed}: {problem}");
    }
    // It is there for a token given the workspace it is of.
    let asked = in_workspace(&theirs, &json!({"feedId": foreign}));
    let there = agent_of(&ts, &ts.client, "read", &[&theirs]).await;
    called(&there, "list_reader_items", &asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_search_or_tags_too_many_are_refused_before_they_are_told_apart() {
    let ts = Setup::native().start().await.init_basic().await;
    let agent = agent_writing(&ts, &ts.client).await;
    let words: Vec<String> = (0..100_000).map(|word: u32| word.to_string()).collect();
    for query in [
        words.join(" "),
        "가".repeat(201),
        "a b c d e f g h i".into(),
    ] {
        let asked = here(&json!({"query": query}));
        let problem = refused(&agent, "list_reader_items", &asked).await;
        assert_eq!(problem["status"], 400, "{problem}");
        assert_eq!(refused_at(&problem), "/query", "{problem}");
    }
    for tags in [&words[..], &words[..11], &vec!["same".to_owned(); 11][..]] {
        let clip = here(&json!({"url": "https://example.com/", "tags": tags}));
        let problem = refused(&agent, "clip_reader_url", &clip).await;
        assert_eq!(problem["status"], 400, "{problem}");
        assert_eq!(refused_at(&problem), "/tags", "{problem}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_new_place_leaves_nothing_of_the_one_before() {
    let ts = Setup::native().start().await.init_basic().await;
    let cafes = a_collection(&ts.client, "Cafés", "cafe_drink").await;
    let agent = agent_writing(&ts, &ts.client).await;
    let link = |name: &str, at: &str| format!("https://www.google.com/maps/place/{name}/@{at},17z");
    let onion = here(&json!({"collectionId": cafes, "title": "Coffee",
                             "locationText": link("Onion", "37.5776,126.9866")}));
    let saved = called(&agent, "save_catalog_entry", &onion).await;
    assert_eq!(saved["location"]["placeName"], "Onion", "{saved}");
    let id = &saved["id"];
    let route = format!(
        "{TEST_WS}/catalogs/{cafes}/entries/{}",
        id.as_str().expect("an id")
    );
    let described = json!({"region": "Jongno", "formattedAddress": "5 Gyedong-gil",
                           "countryCode": "KR"});
    let moved = async |location: &str| {
        // As a person describes the place it is at before it moves.
        let _: CatalogEntry = ts.client.patch(&route, &described).await.ok_json();
        let change = here(&json!({"collectionId": cafes, "entryId": id,
                                  "locationText": location}));
        called(&agent, "save_catalog_entry", &change).await["location"].clone()
    };
    let bare = moved("35.1587, 129.1604").await;
    assert_eq!(
        bare,
        json!({"placeName": "", "region": "", "formattedAddress": "", "countryCode": null,
               "lat": 35.1587, "lng": 129.1604, "mapsUrl": ""}),
        "coordinates have no name"
    );
    let named = link("Mingles", "37.5249,127.0405");
    assert_eq!(
        moved(&named).await,
        json!({"placeName": "Mingles", "region": "", "formattedAddress": "",
               "countryCode": null, "lat": 37.5249, "lng": 127.0405, "mapsUrl": named}),
        "a link says its own"
    );
    let renamed = link("Fuglen", "35.6666,139.6922");
    assert_eq!(moved(&renamed).await["placeName"], "Fuglen");
    assert_eq!(moved("").await, Value::Null, "nothing of it is left");

    // A change of something else leaves the place alone.
    moved(&named).await;
    let stars = here(&json!({"collectionId": cafes, "entryId": id, "rating": 4}));
    let rated = called(&agent, "save_catalog_entry", &stars).await;
    assert_eq!(rated["location"]["placeName"], "Mingles", "{rated}");
    ts.teardown().await;
}

#[tokio::test]
async fn entries_are_given_as_many_as_asked_and_say_whose_memo_was_cut() {
    let ts = Setup::native().start().await.init_basic().await;
    let cafes = a_collection(&ts.client, "Cafés", "cafe_drink").await;
    let agent = agent_writing(&ts, &ts.client).await;
    let memo = "가".repeat(10_000);
    for (title, date) in [
        ("Third", "2026-01-03"),
        ("Second", "2026-01-02"),
        ("First", "2026-01-01"),
    ] {
        let entry = json!({"collectionId": cafes, "title": title, "visitedDate": date,
                           "memo": memo});
        let saved = called(&agent, "save_catalog_entry", &here(&entry)).await;
        assert_eq!(saved["memoTruncated"], false, "alone it fits");
    }
    let listed = called(&agent, "list_catalog_entries", &here(&json!({}))).await;
    assert_eq!(
        each(&listed, "entries", "memoTruncated"),
        [&json!(false), &json!(true), &json!(true)]
    );
    let given: usize = each(&listed, "entries", "memo")
        .into_iter()
        .map(|memo| memo.as_str().map_or(0, str::len))
        .sum();
    assert!((TEXT_BYTES - 3..=TEXT_BYTES).contains(&given), "{given}");

    let two = called(&agent, "list_catalog_entries", &here(&json!({"limit": 2}))).await;
    assert_eq!(each(&two, "entries", "title"), ["Third", "Second"]);
    let rest = here(&json!({"limit": 2, "cursor": two["nextCursor"]}));
    let rest = called(&agent, "list_catalog_entries", &rest).await;
    assert_eq!(each(&rest, "entries", "title"), ["First"]);
    assert!(rest["nextCursor"].is_null(), "{rest}");
    for wrong in [
        json!({"limit": 0}),
        json!({"limit": 101}),
        json!({"query": "a b c d e f g h i j k"}),
    ] {
        let code = rpc_code(&agent, "list_catalog_entries", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    let ten = here(&json!({"query": "a b c d e f g h i j"}));
    let none = called(&agent, "list_catalog_entries", &ten).await;
    assert_eq!(none["entries"], json!([]), "ten words are looked for");
    ts.teardown().await;
}

/// The category an entry is meant to be of is its collection's when it is written.
#[tokio::test]
async fn an_entry_is_refused_in_a_collection_that_became_another_category() {
    let ts = Setup::native().start().await.init_basic().await;
    let shelf = a_collection(&ts.client, "Shelf", "book").await;
    let agent = agent_writing(&ts, &ts.client).await;
    let dune = json!({"collectionId": shelf, "title": "Dune", "category": "book"});
    let saved = called(&agent, "save_catalog_entry", &here(&dune)).await;
    let _: Catalog = ts
        .client
        .patch(
            &format!("{TEST_WS}/catalogs/{shelf}"),
            &json!({"category": "film"}),
        )
        .await
        .ok_json();
    for entry in [Value::Null, saved["id"].clone()] {
        let mut arguments = here(&dune);
        arguments["title"] = json!("Changed");
        if !entry.is_null() {
            arguments["entryId"] = entry;
        }
        let problem = refused(&agent, "save_catalog_entry", &arguments).await;
        assert_eq!(problem["status"], 400, "{problem}");
        assert_eq!(refused_at(&problem), "/category", "{problem}");
    }
    let films = here(&json!({"category": "film"}));
    let listed = called(&agent, "list_catalog_entries", &films).await;
    assert_eq!(each(&listed, "entries", "title"), ["Dune"], "{listed}");
    ts.teardown().await;
}
