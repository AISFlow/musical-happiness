//! Positive parity for board card template operations across organizations.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({
                "title": format!("secret {} tpl board", case.label),
                "visibility": "private",
                "cardIdPrefix": "TPL",
            }),
        )
        .await
        .value();
    let board = case.remember(&made, "id");

    let created = case
        .run(
            "createBoardCardTemplate",
            &[("boardId", &board)],
            json!({
                "name": format!("secret {} meeting", case.label),
                "icon": "📝",
                "titlePattern": format!("{} {{date}}", case.label),
                "defaultProperties": {},
                "bodyMarkdown": "## Notes",
                "isDefault": true,
            }),
        )
        .await
        .value();
    let template = case.remember(&created, "id");
    let params = [
        ("boardId", board.as_str()),
        ("templateId", template.as_str()),
    ];

    case.present("listBoardCardTemplates", &[("boardId", &board)], &template)
        .await;
    case.present("getBoardCardTemplate", &params, &template)
        .await;
    case.run(
        "updateBoardCardTemplate",
        &params,
        json!({"name": format!("secret {} standup", case.label)}),
    )
    .await;
    let card = case
        .run("instantiateBoardCardTemplate", &params, json!({}))
        .await
        .value();
    let _ = case.remember(&card, "id");
    assert_eq!(
        card["cardKey"],
        json!("TPL-1"),
        "instantiated card receives board prefix key"
    );
    case.run("deleteBoardCardTemplate", &params, json!({}))
        .await;
}
