//! An export of the accounting data module: streamed from the service into a new file
//! of a board, attached to a new card, with nothing of who asks sent to the service; one
//! over 50 MiB, declared, streamed or refused by the service, leaves nothing behind.

use fvoci_model::accounting_data::AccountingExport;
use fvoci_model::{Container, ListedFile};
use reqwest::StatusCode;
use serde_json::{Value, json};

use fvoci_store::testing::CONN_STRING_ENV;

use crate::accounting_data::{enabled_with, routes, sent, spec, switch, switched_on};
use crate::board_broadcasts::WorkspaceSocket;
use crate::board_forms::select;
use crate::common::{ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};
use crate::fake_accounting::{ExportBody, FakeAccounting, RELEASE_ID, SMALL_CSV, SPEC_SHA256};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::plans::operator;
use crate::reconcile::ambiguous_commit::blobs_no_row_holds;
use crate::reconcile::commit_proxy::{CommitProxy, Lost, host_of};
use crate::sso::{Passwords, admin_through_provider, require_sso};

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

/// The organization's storage counted for the board `board_id`'s organization, used and
/// reserved together.
async fn storage_of(ts: &TestServer, board_id: &str) -> i64 {
    let org_id = ts.app.store().org_of_container(board_id).await;
    let tenant = fvoci_store::Tenant::org(&org_id.expect("org of board")).expect("org tenant");
    let org_store = ts.app.store().scoped(tenant);
    org_store
        .organization_storage_bytes()
        .await
        .expect("storage")
}

/// An organization that comes to take only its provider's sessions while an export
/// streams stores nothing for a password session it no longer opens to: the export is
/// answered as no route, as at the door, and leaves no file and no byte of storage.
#[tokio::test]
async fn an_export_walled_off_mid_stream_by_the_provider_stores_nothing() {
    let fake = FakeProvider::start().await;
    let bridge = FakeAccounting::start().await;
    let settings = bridge.settings();
    let ts = Setup::local_mode()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let sso_admin = admin_through_provider(&ts, &fake, &org_id).await;
    let op = operator(&ts, &ts.client).await;
    switch(&op, &org_id, &switched_on("walled mid export"))
        .await
        .check_ok();
    let drive = board(&op).await;
    let storage_before = storage_of(&ts, &drive.id).await;

    let (entered, release) = bridge.pause_next_export();
    let walling = async {
        entered.notified().await;
        require_sso(&sso_admin, &org_id, &fake, Passwords::Refused)
            .await
            .check_ok();
        release.notify_one();
    };
    let (walled, ()) = tokio::join!(export(&op, &drive.id), walling);
    assert_eq!(walled.status, StatusCode::NOT_FOUND, "{}", walled.text());
    assert!(
        walled.text().contains("route not found"),
        "{}",
        walled.text()
    );
    assert!(files_of(&sso_admin, &drive.id).await.is_empty(), "no file");
    assert_eq!(storage_of(&ts, &drive.id).await, storage_before, "no byte");
    let stored: AccountingExport = export(&sso_admin, &drive.id).await.created_json();
    assert_eq!(files_of(&sso_admin, &drive.id).await.len(), 1, "{stored:?}");
    ts.teardown().await;
    fake.stop();
}

/// The board's rules run on the card an export makes, and what they did is told with it.
#[tokio::test]
async fn the_rules_of_the_board_run_on_the_card_an_export_makes_and_are_told() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;
    let drive: Container = client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "title": "Data drive",
                "visibility": "private",
                "cardProperties": [select("kind", &["bug", "idea"])],
            }),
        )
        .await
        .created_json();
    let rule = json!({
        "name": "Exports are ideas",
        "trigger": {"type": "cardCreated"},
        "actions": [{"type": "setProperty", "propertyId": "kind",
                     "value": {"kind": "option", "optionId": "idea"}}],
    });
    client
        .post(&format!("{ROOT_WS}/boards/{}/automations", drive.id), &rule)
        .await
        .check_created();
    let me = client.me().await;
    let mut socket = WorkspaceSocket::subscribe(&ts, &client, ROOT_WORKSPACE_ID, &me.id).await;
    socket.drain().await;

    let stored: AccountingExport = export(&client, &drive.id).await.created_json();
    let told = socket.drain().await;
    let told_as_an_idea = told.iter().any(|message| {
        message["type"] == json!("blockChanged")
            && message["block"]["id"] == json!(stored.card_id)
            && message["block"]["fields"]["properties"]["kind"] == json!("idea")
    });
    assert!(told_as_an_idea, "{told:?}");
    ts.teardown().await;
}

/// A status asks the service two things at once, and each counts against the caps: with
/// three of the user's four calls held, it is refused as busy, and asked again once they
/// are done.
#[tokio::test]
async fn a_status_counts_both_of_its_calls_against_the_caps() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;
    let drive = board(&client).await;
    let hold = bridge.hold_exports();
    let status = format!("{ROOT_WS}/accounting-data/status");
    let busy = async {
        hold.entered(3).await;
        let busy = client.get(&status).await;
        hold.release(3);
        busy
    };
    let (first, second, third, busy) = tokio::join!(
        export(&client, &drive.id),
        export(&client, &drive.id),
        export(&client, &drive.id),
        busy,
    );
    assert_eq!(
        busy.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        busy.text()
    );
    for done in [first, second, third] {
        done.check_created();
    }
    client.get(&status).await.check_ok();
    ts.teardown().await;
}

/// The blob held for a file is given back whatever became of the `COMMIT` that was to
/// record it, as its reservation allows only once: with the `COMMIT` lost nothing is
/// left of the blob, and with its answer lost the recorded file keeps it.
#[tokio::test]
async fn a_lost_commit_gives_the_held_blob_back_and_a_lost_answer_keeps_it() {
    let bridge = FakeAccounting::start().await;
    let upstream = std::env::var(CONN_STRING_ENV).expect("the database of the tests");
    let proxy = CommitProxy::start(host_of(&upstream)).await;
    let (port, settings) = (proxy.port(), bridge.settings());
    let ts = Setup::native()
        .configure(move |config| {
            config.accounting_data = settings;
            config.database_connection = CommitProxy::through(port, &config.database_connection);
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    switch(&op, &org_id, &switched_on("research pilot"))
        .await
        .check_ok();
    let drive = board(&op).await;
    for (lost, files) in [(Lost::Commit, 0), (Lost::Answer, 1)] {
        proxy.lose(lost, "INSERT INTO files (");
        let status = export(&op, &drive.id).await.status;
        assert!(proxy.lost(), "the file's transaction was the one lost");
        assert!(status.is_server_error(), "{lost:?}: {status}");
        assert_eq!(
            blobs_no_row_holds(&ts).await,
            Vec::<String>::new(),
            "{lost:?}"
        );
        let reservations = ts
            .app
            .store()
            .system()
            .texts_unchecked("SELECT id::text FROM storage_reservations")
            .await
            .expect("the reservations are read");
        assert_eq!(reservations, Vec::<String>::new(), "{lost:?}");
        assert_eq!(files_of(&op, &drive.id).await.len(), files, "{lost:?}");
    }
    ts.teardown().await;
}
