//! Positive parity for workspace-scoped bi-directional synced block operations.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let wiki = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("secret {} synced wiki", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki_id = case.remember(&wiki, "id");
    let page = case
        .run(
            "createPage",
            &[("wikiId", wiki_id.as_str())],
            json!({"title": "Synced host page"}),
        )
        .await
        .value();
    let page_id = case.remember(&page, "id");

    let created = case
        .run(
            "createSyncedBlock",
            &[],
            json!({
                "sourceContainerId": wiki_id,
                "blockId": page_id,
                "title": format!("secret {} synced title", case.label),
                "bodyJson": {
                    "type": "doc",
                    "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Shared line"}]}]
                }
            }),
        )
        .await
        .value();
    let sb_id = case.remember(&created, "id");
    let params = [("syncedBlockId", sb_id.as_str())];

    case.present("getSyncedBlock", &params, &sb_id).await;
    case.run(
        "updateSyncedBlock",
        &params,
        json!({
            "expectedVersion": 1,
            "title": format!("secret {} synced v2", case.label),
            "bodyJson": {
                "type": "doc",
                "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Updated line"}]}]
            }
        }),
    )
    .await;

    let board = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("secret {} synced board", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let board_id = case.remember(&board, "id");
    let card = case
        .run(
            "createCard",
            &[("boardId", board_id.as_str())],
            json!({"title": "Synced host card"}),
        )
        .await
        .value();
    let card_id = case.remember(&card, "id");

    case.run(
        "attachSyncedBlockUsage",
        &params,
        json!({"containerId": board_id, "blockId": card_id}),
    )
    .await;
    case.run(
        "detachSyncedBlockUsage",
        &[
            ("syncedBlockId", sb_id.as_str()),
            ("blockId", card_id.as_str()),
        ],
        json!({}),
    )
    .await;
    case.run("deleteSyncedBlock", &params, json!({})).await;
}
