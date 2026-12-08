//! An export of the accounting data module: streamed from the service into a new file
//! of a board, attached to a new card, with nothing of who asks sent to the service; one
//! over 50 MiB, declared, streamed or refused by the service, leaves nothing behind.

use fvoci_model::accounting_data::AccountingExport;
use fvoci_model::{Container, ListedFile};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::accounting_data::{enabled_with, routes, sent, spec};
use crate::common::{ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS};
use crate::fake_accounting::{ExportBody, FakeAccounting, RELEASE_ID, SMALL_CSV, SPEC_SHA256};

/// One byte over what an export may be.
const OVER: usize = 50 * 1024 * 1024 + 1;

async fn board(client: &Client) -> Container {
    client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "title": "Data drive",
                "visibility": "private",
            }),
        )
        .await
        .created_json()
}

async fn files_of(client: &Client, board_id: &str) -> Vec<ListedFile> {
    client
        .get(&format!("{ROOT_WS}/containers/{board_id}/files"))
        .await
        .ok_json()
}

async fn export(client: &Client, board_id: &str) -> ApiResponse {
    let [_, _, _, (_, _, mut body), _] = routes();
    body["containerId"] = json!(board_id);
    client
        .post(&format!("{ROOT_WS}/accounting-data/export-to-drive"), &body)
        .await
}

/// An export is streamed into a file of the board and attached to a new card; one over
/// 50 MiB, declared or streamed, is refused and leaves nothing behind.
#[tokio::test]
async fn an_export_streams_into_a_board_file_and_one_too_large_leaves_nothing() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;
    let drive = board(&client).await;
    let stored: AccountingExport = export(&client, &drive.id).await.created_json();
    assert_eq!(stored.name, "panel.csv");
    assert_eq!(stored.size, u64::try_from(SMALL_CSV.len()).expect("small"));
    assert_eq!(stored.spec_sha256, SPEC_SHA256);
    assert_eq!(stored.release_id, RELEASE_ID);
    assert_eq!(stored.rows, Some(2));
    assert_eq!(
        sent(&bridge, "/v1/extract/export"),
        json!({ "spec": spec(), "format": "csv", "allowLicensed": false }),
        "no name, board or person goes to the service"
    );
    let export_headers = bridge
        .requests()
        .into_iter()
        .rev()
        .find(|request| request.path == "/v1/extract/export")
        .expect("export request")
        .headers;
    assert!(
        !export_headers
            .iter()
            .any(|(name, value)| name == "accept" && value == "application/json"),
        "binary/CSV export must not force Accept: application/json: {export_headers:?}"
    );
    let bytes = client
        .get(&format!(
            "{ROOT_WS}/containers/{}/files/{}",
            drive.id, stored.file_id
        ))
        .await;
    assert_eq!(String::from_utf8_lossy(&bytes.body), SMALL_CSV);
    let attachments: Vec<Value> = client
        .get(&format!(
            "{ROOT_WS}/boards/{}/cards/{}/attachments",
            drive.id, stored.card_id
        ))
        .await
        .ok_json();
    assert_eq!(attachments.len(), 1, "{attachments:?}");

    let before = files_of(&client, &drive.id).await.len();
    for body in [
        ExportBody::Declared(OVER),
        ExportBody::Streamed(OVER),
        ExportBody::Refused,
    ] {
        bridge.export_with(body);
        let refused = export(&client, &drive.id).await;
        assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE, "{body:?}");
        assert_eq!(files_of(&client, &drive.id).await.len(), before, "{body:?}");
    }
    let usage = ts
        .app
        .store()
        .upload_usage(&client.me().await.id, i64::MAX)
        .await;
    assert_eq!(usage.expect("usage").user_sessions, 0, "no upload is held");

    // The second user is in the root workspace too, as everybody is, and not on the board.
    let private: Container = client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({ "workspaceId": ROOT_WORKSPACE_ID, "title": "Mine", "visibility": "private" }),
        )
        .await
        .created_json();
    bridge.export_with(ExportBody::Small);
    let denied = export(&ts.client2, &private.id).await;
    assert_eq!(
        denied.status,
        StatusCode::NOT_FOUND,
        "a private board of another"
    );

    // Blank, dot or directory-only export filenames are refused before appending an extension.
    for bad in ["", "   ", ".", "..", "dir/"] {
        let [_, _, _, (_, _, mut body), _] = routes();
        body["containerId"] = json!(drive.id);
        body["fileName"] = json!(bad);
        let refused = client
            .post(&format!("{ROOT_WS}/accounting-data/export-to-drive"), &body)
            .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{bad:?}");
        assert!(
            String::from_utf8_lossy(&refused.body).contains("fileName"),
            "{bad:?}: {}",
            refused.text()
        );
    }
    ts.teardown().await;
}

/// Template boards are rejected with 404 before calling the service; revoking board edit
/// permission mid-export rolls back atomically with zero orphaned files or storage quota.
#[tokio::test]
async fn template_boards_are_refused_and_mid_export_revocation_leaves_no_orphan_file_or_quota() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;

    // 1. Template board in the workspace must be refused with 404 without calling the bridge.
    let template: Container = client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "title": "Template board",
                "visibility": "open",
                "isTemplate": true,
            }),
        )
        .await
        .created_json();
    let before_calls = bridge.requests().len();
    let rejected = export(&client, &template.id).await;
    assert_eq!(rejected.status, StatusCode::NOT_FOUND, "template board");
    assert_eq!(
        bridge.requests().len(),
        before_calls,
        "bridge must not be called for a template board"
    );

    // 2. Give user2 Editor on a private board, pause the export mid-flight, demote user2
    //    to Viewer, and resume: export fails with 403 and leaves zero files and zero extra
    //    org storage bytes.
    let drive = board(&client).await;
    let user2 = ts.client2.me().await;
    client
        .post(
            &format!("{ROOT_WS}/containers/{}/members", drive.id),
            &json!({ "userId": user2.id, "role": "editor" }),
        )
        .await
        .check_ok();
    let org_id = ts
        .app
        .store()
        .org_of_container(&drive.id)
        .await
        .expect("org of board");
    let org_store = ts
        .app
        .store()
        .scoped(fvoci_store::Tenant::org(&org_id).expect("org tenant"));
    let storage_before = org_store
        .organization_storage_bytes()
        .await
        .expect("storage before");

    let (entered, release) = bridge.pause_next_export();
    let export_fut = export(&ts.client2, &drive.id);
    let demote_fut = async {
        entered.notified().await;
        client
            .put(
                &format!("{ROOT_WS}/containers/{}/members/{}", drive.id, user2.id),
                &json!({ "role": "viewer" }),
            )
            .await
            .check_ok();
        release.notify_one();
    };
    let (res, ()) = tokio::join!(export_fut, demote_fut);
    assert_eq!(
        res.status,
        StatusCode::FORBIDDEN,
        "revoked mid-export: {}",
        res.text()
    );
    assert!(
        files_of(&client, &drive.id).await.is_empty(),
        "failed export must not leave an orphan file"
    );
    let storage_after = org_store
        .organization_storage_bytes()
        .await
        .expect("storage after");
    assert_eq!(
        storage_after, storage_before,
        "failed export must not leak org storage quota"
    );

    ts.teardown().await;
}
