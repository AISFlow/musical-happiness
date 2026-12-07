//! Positive parity for what a board computes (formulas and rollups).

use serde_json::json;

use super::Case;

/// A board with an estimate and a formula of it: its computed values read, and another
/// formula tried on it.
pub(super) async fn computed(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({
                "title": format!("{} plan", case.label),
                "visibility": "private",
                "cardProperties": [
                    {"id": "est", "name": "Estimate", "type": "number", "options": []},
                    {"id": "double", "name": "Double", "type": "formula", "options": [],
                     "formula": "prop(\"Estimate\") * 2"},
                ],
            }),
        )
        .await
        .value();
    let board = case.remember(&made, "id");
    let at = &[("boardId", board.as_str())];
    let card = case
        .run(
            "createCard",
            at,
            json!({"title": format!("{} estimate", case.label), "properties": {"est": "3"}}),
        )
        .await
        .value();
    let card = case.remember(&card, "id");
    case.present("getBoardComputed", at, &card).await;
    case.run(
        "previewBoardFormula",
        at,
        json!({"formula": "prop(\"Estimate\") + 1"}),
    )
    .await;
}
