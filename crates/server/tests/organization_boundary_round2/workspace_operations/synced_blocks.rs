//! Positive parity for workspace-scoped synced block operations.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let wiki_id = case
        .make(
            "createWiki",
            &[],
            json!({"title": format!("secret {} synced wiki", case.label), "visibility": "private"}),
        )
        .await;
    let sb_id = case
        .make(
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
        .await;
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
