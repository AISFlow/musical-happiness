//! Positive parity for the accounting data module: on for each founder's organization
//! (by the store's operator switch, since the second founder is no operator), every
//! route of it answers alike in both, against the same fake service; an export is a
//! file of the founder's own board.

use fvoci_model::accounting_data::OperatorSecretModulesRequest;
use fvoci_model::{OperatorAuditChannel, OperatorAuditOutcome};
use fvoci_store::NewOperatorAudit;
use serde_json::json;

use super::Case;
use super::service::send_operator_case;
use crate::common::TestServer;

/// The operator's read and switch of the organization's secret modules, as every
/// operator operation: the first founder (an operator past `confirmPassword`) is
/// answered, the second refused.
pub(super) async fn operator(case: &mut Case) {
    let org = case.org.clone();
    let at = [("orgId", org.as_str())];
    send_operator_case(case, "operatorGetOrgSecretModules", &at, &json!({})).await;
    let on = json!({"secretAccountingEnabled": true, "reason": "parity secret module"});
    send_operator_case(case, "operatorSetOrgSecretModules", &at, &on).await;
}

/// The module's routes, on for the founder's organization: run while the founder is in
/// it, before `service::exercise`, which ends with their leaving it.
pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let switched = server
        .app
        .store()
        .switch_secret_modules(
            &case.org,
            &OperatorSecretModulesRequest {
                secret_accounting_enabled: true,
                reason: "research pilot".to_owned(),
            },
            &NewOperatorAudit {
                actor_user_id: None,
                actor_channel: OperatorAuditChannel::WebAdmin,
                client_ip: "127.0.0.1",
                user_agent: "parity",
                action: "set_secret_modules",
                subject_user_id: None,
                target_org_id: Some(&case.org),
                reason: "parity accounting",
                outcome: OperatorAuditOutcome::Succeeded,
                detail: json!({}).into(),
                created_at: 1_800_000_000_000,
            },
        )
        .await
        .expect("the module is switched on");
    assert!(switched.is_some(), "a shared organization is switchable");
    let spec = json!({ "variables": ["v_alpha"], "curatedView": "panel_a" });
    case.run("getAccountingDataStatus", &[], json!({})).await;
    case.run("getAccountingDictionary", &[], json!({})).await;
    case.run(
        "previewAccountingExtraction",
        &[],
        json!({ "extraction": { "spec": spec }, "limit": 5 }),
    )
    .await;
    case.run(
        "resolveAccountingLineage",
        &[],
        json!({ "table": "synthetic_table", "obsId": "o-1" }),
    )
    .await;
    let board = case
        .run(
            "createBoard",
            &[],
            json!({ "title": format!("{} extracts", case.label), "visibility": "private" }),
        )
        .await
        .value();
    let board = case.remember(&board, "id");
    let stored = case
        .run(
            "exportAccountingExtraction",
            &[],
            json!({
                "extraction": { "spec": spec },
                "format": "csv",
                "fileName": "panel",
                "containerId": board,
            }),
        )
        .await
        .value();
    case.remember(&stored, "fileId");
    case.remember(&stored, "cardId");
}
