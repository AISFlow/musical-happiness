//! A goal of the founder's for the boundary sweep, with a key result and a check-in.

use serde_json::json;

use super::super::common::Client;
use super::text;

/// A goal of the founder's with a key result counting the cards of `board` done, and a
/// check-in: the member works on them as on any goal of the workspace.
pub(super) async fn goal_on_the_board(founder: &Client, at: &str, board: &str) -> [String; 3] {
    let goal = founder
        .post(&format!("{at}/goals"), &json!({"title": "Launch"}))
        .await;
    let goal = text(&goal.value()["goal"], "id");
    let kr = founder
        .post(
            &format!("{at}/goals/{goal}/key-results"),
            &json!({"title": "Cards", "sourceKind": "board_cards_done", "sourceContainerId": board}),
        )
        .await;
    let checkin = founder
        .post(
            &format!("{at}/goals/{goal}/checkins"),
            &json!({"status": "on_track"}),
        )
        .await;
    let checkin = text(&checkin.value()["checkin"], "id");
    [goal, text(&kr.value(), "id"), checkin]
}

/// `path` with the goal, its key result and its check-in of `goal` in their places.
pub(super) fn fill(path: &str, goal: &[String; 3]) -> String {
    path.replace("{goalId}", &goal[0])
        .replace("{keyResultId}", &goal[1])
        .replace("{checkinId}", &goal[2])
}
