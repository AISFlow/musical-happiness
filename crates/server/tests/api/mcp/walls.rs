//! What no tool that looks across a workspace passes: a diary, a workspace that is not the
//! token's, a board of another workspace, and a workspace the person is a guest of.

mod diary_identifiers;

use serde_json::{Value, json};

use super::boards::{day, due};
use super::expansion::join_another_org;
use super::records::{each, here, in_workspace};
use crate::api_tokens::agent_writing;
use crate::api_tokens_diaries::{Space, WORD, a_space_with_a_diary};
use crate::calendar_feed::{create_card, due_board};
use crate::common::{
    Client, HIDDEN_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID,
};
use crate::diaries::last_of;
use crate::guests::guest_of_the_workspace;
use crate::mcp::{call, called, refused};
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
