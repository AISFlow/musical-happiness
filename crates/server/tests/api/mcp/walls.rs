//! What no tool that looks across a workspace passes: a diary, a workspace that is not the
//! token's, a board of another workspace, and a workspace the person is a guest of.

use serde_json::{Map, Value, json};

use super::boards::{day, due};
use super::expansion::join_another_org;
use super::records::{each, here, in_workspace};
use crate::api_tokens::agent_writing;
use crate::api_tokens_diaries::{Space, WORD, a_space_with_a_diary, agent_of_the_space};
use crate::calendar_feed::{create_card, due_board};
use crate::common::{
    Client, HIDDEN_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID,
};
use crate::diaries::last_of;
use crate::guests::guest_of_the_workspace;
use crate::mcp::{call, called, refused, request, send};
use crate::obsidian_vault::{page_of, says, text, wiki_of};
use crate::references::let_read;

/// The tools that write.
pub(super) const WRITES: [&str; 21] = [
    "save_card",
    "save_cards",
    "save_page_or_unit",
    "post_comment",
    "save_time_entry",
    "delete_time_entry",
    "record_unit_review",
    "set_automation_enabled",
    "create_review_card",
    "paper_ingest_identifier",
    "create_journal_entry",
    "update_journal_entry",
    "save_trip_note",
    "save_trip_expense",
    "log_routine",
    "record_goal_checkin",
    "clip_reader_url",
    "save_catalog_entry",
    "review_fsrs_card",
    "update_review_card",
    "set_booking_status",
];

/// The tools of a workspace as a whole, asked of the container `container` and of `item`
/// on it.
fn asked_of(container: &str, item: &str) -> [(&'static str, Value); 13] {
    [
        ("get_board_insights", json!({"boardId": container})),
        ("list_board_views", json!({"boardId": container})),
        ("list_board_forms", json!({"boardId": container})),
        ("list_page_backlinks", json!({"itemId": item})),
        ("list_unlinked_mentions", json!({"itemId": item})),
        ("get_workspace_graph", json!({"containerId": container})),
        ("get_workspace_graph", json!({"focusId": item})),
        (
            "list_page_revisions",
            json!({"wikiId": container, "pageId": item}),
        ),
        ("get_fsrs_stats", json!({"deckContainerId": container})),
        ("list_bookings", json!({"bookingLinkId": container})),
        (
            "review_fsrs_card",
            json!({"cardId": item, "rating": "good"}),
        ),
        ("update_review_card", json!({"cardId": item, "front": "?"})),
        (
            "set_booking_status",
            json!({"bookingLinkId": container, "bookingId": item, "status": "cancelled"}),
        ),
    ]
}

/// The same tools asked of all there is, and the time logged on `container`.
pub(super) fn asked_of_all(container: &str) -> [(&'static str, Value); 10] {
    let (from, to) = (1_709_000_000_000_i64, 1_710_000_000_000_i64);
    [
        ("list_my_work", json!({"daysAhead": 90})),
        ("get_workspace_graph", json!({})),
        ("get_time_summary", json!({"from": from, "to": to})),
        (
            "get_time_summary",
            json!({"from": from, "to": to, "containerId": container}),
        ),
        ("get_active_timer", json!({})),
        ("get_fsrs_stats", json!({})),
        (
            "list_calendar_events",
            json!({"from": "2024-02-01", "to": "2024-03-31"}),
        ),
        (
            "list_calendar_events",
            json!({"from": day(-30), "to": day(30)}),
        ),
        ("list_booking_links", json!({})),
        ("list_bookings", json!({})),
    ]
}

/// Checks that each tool finds neither `container` nor `item` in the workspace.
async fn check_not_there(agent: &Client, workspace: &str, (container, item): (&str, &str)) {
    for (tool, arguments) in asked_of(container, item) {
        let problem = refused(agent, tool, &in_workspace(workspace, &arguments)).await;
        assert_eq!(problem["status"], 404, "{tool} {arguments}: {problem}");
        let said = problem.to_string();
        assert!(!said.contains(WORD) && !said.contains(item), "{said}");
    }
}

#[tokio::test]
async fn no_tool_tells_of_a_diary_its_days_or_what_it_links_and_names() {
    let Space {
        ws,
        own,
        diary_id,
        entry,
        file_id,
        agent,
        th,
        ..
    } = a_space_with_a_diary().await;
    let client = &th.client;
    // Pages of the same space called as the diary says, one of which it links.
    let wiki = wiki_of(client, &ws, "Notes").await;
    let page = page_of(client, &ws, &wiki, WORD).await;
    let link = json!({"type": "reference", "attrs": {"id": page}});
    let naming = page_of(client, &ws, &wiki, "Naming").await;
    let linking = page_of(client, &ws, &wiki, "Linking").await;
    let pages = format!("{ws}/wikis/{wiki}/pages");
    let said = json!([text(&format!("{WORD} seen "))]);
    says(client, &format!("{pages}/{naming}"), said).await;
    says(client, &format!("{pages}/{linking}"), json!([link])).await;
    let said = json!([text(&format!("{WORD} seen ")), link]);
    says(client, &entry, said).await;

    let entry_id = last_of(&entry);
    for workspace in [own.as_str(), TEST_WORKSPACE_ID] {
        check_not_there(&agent, workspace, (&diary_id, entry_id)).await;
        for (tool, arguments) in asked_of_all(&diary_id) {
            let told = call(&agent, tool, &in_workspace(workspace, &arguments)).await;
            let told = told.to_string();
            for secret in [WORD, entry_id, &diary_id, &file_id, "2024-02-29"] {
                assert!(!told.contains(secret), "{tool} {arguments}: {told}");
            }
        }
    }
    // Of what links and names the pages, the diary alone is left out.
    for (item, tool, list, id, found) in [
        (
            &page,
            "list_page_backlinks",
            "backlinks",
            "id",
            vec![&linking],
        ),
        (
            &page,
            "list_unlinked_mentions",
            "mentions",
            "sourceId",
            vec![&naming],
        ),
    ] {
        let told = in_workspace(&own, &json!({"itemId": item}));
        let told = called(&agent, tool, &told).await;
        assert_eq!(each(&told, list, id), found, "{told}");
        assert!(!told.to_string().contains(entry_id), "{told}");
    }
    th.teardown().await;
}

/// Whether the argument `name` identifies one thing.
fn is_id(name: &str) -> bool {
    name == "id" || name.ends_with("Id")
}

/// The calls of `tool`, as the server lists it, about a diary, its entry and its file in the
/// workspace `own`: with what it requires, then with each identifier it may take, then all.
fn calls_about(tool: &Value, own: &str, [diary, entry, file]: [&str; 3]) -> Vec<Value> {
    let schema = &tool["inputSchema"];
    let value = |name: &str| {
        let takes = &schema["properties"][name];
        let kind = takes["type"].as_str().or(takes["type"][0].as_str());
        // One that may be left out has its words in the first of its shapes.
        let word = [&takes["enum"][0], &takes["oneOf"][0]["enum"][0]];
        if let Some(word) = word.into_iter().find(|word| word.is_string()) {
            return word.clone();
        }
        match (name, kind) {
            ("workspaceId", _) => json!(own),
            ("fileId", _) => json!(file),
            (
                "boardId" | "bookingLinkId" | "collectionId" | "containerId" | "courseId"
                | "deckContainerId" | "journalId" | "sourceContainerId" | "tripId" | "wikiId",
                _,
            ) => json!(diary),
            ("cardIds", _) => json!([entry]),
            ("cardKind", _) => json!("qa"),
            ("date" | "from" | "to", Some("string")) => json!("2024-02-29"),
            ("format", _) => json!("bibtex"),
            ("to", _) => json!(2),
            ("sourceKind", _) => json!("wiki"),
            (_, Some("integer")) => json!(1),
            (_, Some("boolean")) => json!(false),
            (_, Some("array")) => json!([WORD]),
            _ if is_id(name) => json!(entry),
            _ => json!(WORD),
        }
    };
    let required = schema["required"].as_array().into_iter().flatten();
    // What a write says beside: the schema does not tell which of them it needs.
    let said = [
        "back",
        "endedAt",
        "kind",
        "sourceKind",
        "startedAt",
        "title",
    ];
    let said = said
        .into_iter()
        .filter(|name| !schema["properties"][*name].is_null());
    let base: Map<String, Value> = required
        .filter_map(Value::as_str)
        .chain(said)
        .map(|name| (name.to_owned(), value(name)))
        .collect();
    let properties = schema["properties"].as_object().into_iter().flatten();
    let optional: Map<String, Value> = properties
        .filter(|(name, _)| is_id(name) && !base.contains_key(*name))
        .map(|(name, _)| (name.clone(), value(name)))
        .collect();
    let with = |more: Map<String, Value>| {
        json!(base.clone().into_iter().chain(more).collect::<Map<_, _>>())
    };
    let each = optional
        .iter()
        .map(|(name, id)| with(Map::from_iter([(name.clone(), id.clone())])));
    let mut calls: Vec<Value> = std::iter::once(with(Map::new())).chain(each).collect();
    if optional.len() > 1 {
        calls.push(with(optional));
    }
    calls
}

/// Every tool the server lists, one added later too, is asked about the diary by each
/// identifier it takes: it finds nothing, or answers without a word of it.
#[tokio::test]
async fn no_listed_tool_reads_or_writes_a_diary_named_in_any_argument() {
    let space = a_space_with_a_diary().await;
    let client = &space.th.client;
    // More calls than one token may make in a minute.
    let agents = [&space.agent, &agent_of_the_space(&space.th).await];
    let ids = [&space.diary_id, last_of(&space.entry), &space.file_id];
    let days = format!("{}/days?from=2024-01-01&to=2024-12-31", space.diary);
    let diary: Value = client.get(&days).await.ok_json();
    let entry: Value = client.get(&space.entry).await.ok_json();
    let listed = send(agents[0], &request("tools/list", &json!({}))).await;
    let listed: Value = listed.ok_json();
    let (mut asked, mut unasked) = (agents.iter().cycle(), Vec::new());
    for tool in listed["result"]["tools"].as_array().expect("tools") {
        let name = tool["name"].as_str().expect("a name");
        let (mut names_it, mut let_in) = (false, false);
        for arguments in calls_about(tool, &space.own, ids) {
            let names = ids.iter().any(|id| arguments.to_string().contains(id));
            names_it |= names;
            let params = json!({"name": name, "arguments": arguments});
            let agent = asked.next().expect("an agent");
            let told = send(agent, &request("tools/call", &params)).await;
            let told: Value = told.ok_json();
            // A call refused for its shape has not come to the diary.
            let Some(text) = told["result"]["content"][0]["text"].as_str() else {
                continue;
            };
            let said: Value = serde_json::from_str(text).expect("the text is JSON");
            let refused = told["result"]["isError"] == true;
            let_in |= names && (!refused || said["status"] == 404);
            for secret in ids.into_iter().chain(["moon.png", "봤다"]) {
                assert!(!text.contains(secret), "{name} {arguments}: {text}");
            }
        }
        if names_it && !let_in {
            unasked.push(name);
        }
    }
    assert_eq!(unasked, [""; 0], "every call was refused for its shape");
    let after: Value = client.get(&days).await.ok_json();
    assert_eq!(after, diary, "no tool wrote to the diary");
    let after: Value = client.get(&space.entry).await.ok_json();
    assert_eq!(after, entry, "nor to its entry");
    space.th.teardown().await;
}

#[tokio::test]
async fn no_tool_reaches_past_the_workspace_of_the_token() {
    let ts = Setup::native().start().await.init_basic().await;
    let me = ts.client.me().await.id;
    let elsewhere = due_board(&ts.client, ROOT_WS, "private", "Elsewhere").await;
    let card = create_card(&ts.client, ROOT_WS, &elsewhere, "card", &me, due(1), "todo").await;
    let theirs = join_another_org(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;

    check_not_there(&agent, TEST_WORKSPACE_ID, (&elsewhere, &card)).await;
    // What has not the form of an identifier names nothing either.
    check_not_there(&agent, TEST_WORKSPACE_ID, ("no-id", "no-id")).await;
    for (tool, arguments) in asked_of_all(&elsewhere) {
        let told = called(&agent, tool, &here(&arguments)).await.to_string();
        assert!(
            !told.contains(&elsewhere) && !told.contains(&card),
            "{told}"
        );
        for workspace in [theirs.as_str(), HIDDEN_WORKSPACE_ID, UNKNOWN_ID] {
            let arguments = in_workspace(workspace, &arguments);
            let problem = refused(&agent, tool, &arguments).await;
            assert_eq!(problem["status"], 404, "{tool} {arguments}: {problem}");
        }
    }
    for workspace in [theirs.as_str(), HIDDEN_WORKSPACE_ID] {
        check_not_there(&agent, workspace, (&elsewhere, &card)).await;
    }
    ts.teardown().await;
}

/// A token is for the workspaces its owner works in: once they are a guest of one, it
/// reaches nothing there, the board they were invited to neither.
#[tokio::test]
async fn the_token_of_a_guest_reaches_no_tool_in_the_workspace() {
    let ts = Setup::native().start().await.init_basic().await;
    let owner = &ts.client;
    let agent = agent_writing(&ts, &ts.client2).await;
    let guest = ts.client2.me().await.id;
    let invited = due_board(owner, TEST_WS, "private", "Invited").await;
    let_read(owner, &invited, &guest).await;
    let card = create_card(owner, TEST_WS, &invited, "mine", &guest, due(2), "todo").await;
    let told = called(&agent, "list_my_work", &here(&json!({}))).await;
    assert_eq!(
        each(&told, "cards", "cardId"),
        [&card],
        "as a member: {told}"
    );

    guest_of_the_workspace(&ts).await;
    check_not_there(&agent, TEST_WORKSPACE_ID, (&invited, &card)).await;
    for (tool, arguments) in asked_of_all(&invited) {
        let problem = refused(&agent, tool, &here(&arguments)).await;
        assert_eq!(problem["status"], 404, "{tool} {arguments}: {problem}");
    }
    ts.teardown().await;
}
