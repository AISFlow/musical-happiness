//! Positive parity for workspace-scoped synced block operations.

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
    let created = case
        .run(
            "createSyncedBlock",
            &[],
            json!({
                "sourceContainerId": wiki_id,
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

    case.run("deleteSyncedBlock", &params, json!({})).await;
}
