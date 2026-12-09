//! Positive parity for the goals of a workspace: a year's goal and a quarter's under it,
//! a key result kept by hand and one that counts the cards of a board of the founder's,
//! and a weekly check-in, each made, read, changed and removed in both organizations.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("{} goal board", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let board = case.remember(&made, "id");
    let made = case
        .run(
            "createGoal",
            &[],
            json!({"title": format!("{} year", case.label), "periodLabel": "2026",
                "startDate": "2026-01-01", "dueDate": "2026-12-31"}),
        )
        .await
        .value();
    let year = case.remember(&made["goal"], "id");
    let made = case
        .run(
            "createGoal",
            &[],
            json!({"title": format!("{} quarter", case.label), "periodLabel": "2026 Q4",
                "parentGoalId": year}),
        )
        .await
        .value();
    let quarter = case.remember(&made["goal"], "id");
    let at_goal = &[("goalId", quarter.as_str())];
    let made = case
        .run(
            "createGoalKeyResult",
            at_goal,
            json!({"title": "Pages", "targetValue": 10, "currentValue": 4, "unit": "pages"}),
        )
        .await
        .value();
    let manual = case.remember(&made, "id");
    let made = case
        .run(
            "createGoalKeyResult",
            at_goal,
            json!({"title": "Cards", "sourceKind": "board_cards_done", "targetValue": 5,
                "sourceContainerId": board}),
        )
        .await
        .value();
    let counted = case.remember(&made, "id");
    let at_manual = &[
        ("goalId", quarter.as_str()),
        ("keyResultId", manual.as_str()),
    ];
    case.run("patchGoalKeyResult", at_manual, json!({"currentValue": 6}))
        .await;
    let made = case
        .run(
            "createGoalCheckin",
            at_goal,
            json!({"status": "at_risk", "progressNote": "Half way", "blockersNote": "Review",
                "nextFocusNote": "Ship"}),
        )
        .await
        .value();
    let checkin = case.remember(&made["checkin"], "id");
    case.present("listGoals", &[], &quarter).await;
    case.present("getGoal", at_goal, &counted).await;
    case.present("listGoalCheckins", at_goal, &checkin).await;
    case.run(
        "patchGoal",
        at_goal,
        json!({"title": format!("{} quarter, again", case.label)}),
    )
    .await;
    let at_checkin = &[
        ("goalId", quarter.as_str()),
        ("checkinId", checkin.as_str()),
    ];
    case.run("deleteGoalCheckin", at_checkin, json!({})).await;
    case.run("deleteGoalKeyResult", at_manual, json!({})).await;
    case.run("deleteGoal", &[("goalId", year.as_str())], json!({}))
        .await;
}
