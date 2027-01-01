//! The operations of the instance's operator, which the first founder may ask and the
//! later one may not.

use serde_json::json;

use super::super::{ApiResponse, Case, Client, TestServer};
use super::org_store;

/// Exercises the 12 SaaS operator compliance endpoints and the 2 of the organizations'
/// plans: Founder 1 (instance admin after `confirmPassword`) succeeds on every operation,
/// whereas Founder 2 (organization owner without instance authority) receives
/// `403 Forbidden` (`admin_required`) on every one.
pub(super) async fn operator_compliance(case: &mut Case, server: &TestServer) {
    type OperatorCase<'a> = (&'static str, Vec<(&'a str, &'a str)>, serde_json::Value);
    let mut disposable = fvoci_model::User {
        id: fvoci_model::new_id(),
        username: format!("{}-disposable", case.label),
        email: format!("{}-disposable@example.test", case.label),
        ..fvoci_model::User::default()
    };
    org_store(case, server)
        .create_user(&mut disposable)
        .await
        .expect("disposable user created");
    let target = disposable.id.clone();
    let org = case.org.clone();
    let reason = json!({"reason": "parity compliance check"});

    let cases: [OperatorCase<'_>; 16] = [
        ("operatorOverview", vec![], json!({})),
        (
            "operatorUpdatePolicies",
            vec![],
            json!({"termsVersion": "", "privacyVersion": "", "reason": "parity policy check"}),
        ),
        (
            "operatorSearchUsers",
            vec![],
            json!({"query": disposable.username, "reason": "parity lookup"}),
        ),
        (
            "operatorGetPersonalDataPackage",
            vec![("userId", target.as_str())],
            reason.clone(),
        ),
        (
            "operatorSetUserSuspension",
            vec![("userId", target.as_str())],
            json!({"suspended": true, "reason": "parity suspend"}),
        ),
        (
            "operatorVerifyUserEmail",
            vec![("userId", target.as_str())],
            reason.clone(),
        ),
        (
            "operatorEraseUser",
            vec![("userId", target.as_str())],
            reason.clone(),
        ),
        (
            "operatorGetOrgEntitlements",
            vec![("orgId", org.as_str())],
            json!({}),
        ),
        (
            "operatorSetOrgEntitlements",
            vec![("orgId", org.as_str())],
            json!({"tier": "free", "alphaEarlyAdopter": false, "reason": "parity plan"}),
        ),
        (
            "operatorQuotePlan",
            vec![],
            json!({"tier": "team", "billingMode": "per_seat", "seats": 3}),
        ),
        ("operatorListPendingOrgDeletions", vec![], json!({})),
        ("operatorProductStats", vec![], json!({})),
        (
            "operatorReleaseOrgSso",
            vec![("orgId", org.as_str())],
            reason.clone(),
        ),
        ("operatorListPrivilegeRegister", vec![], json!({})),
        ("operatorListDestructionRegister", vec![], json!({})),
        ("operatorListAuditRegister", vec![], json!({})),
    ];

    let mut newest_audit_id = fvoci_model::new_id();
    for (op, params, body) in cases {
        let res = send_operator_case(case, op, &params, &body).await;
        if case.instance_admin
            && op == "operatorListAuditRegister"
            && let Some(id) = res.value()["entries"][0]["id"].as_str()
        {
            id.clone_into(&mut newest_audit_id);
        }
    }
    send_operator_case(
        case,
        "operatorInspectAuditRegister",
        &[],
        &json!({
            "upToId": newest_audit_id,
            "note": "parity monthly inspection"
        }),
    )
    .await;
}

pub(in super::super) async fn send_operator_case(
    case: &mut Case,
    op: &'static str,
    params: &[(&str, &str)],
    body: &serde_json::Value,
) -> ApiResponse {
    let req = case.request(op, params).json(body);
    let res = Client::send(req).await;
    if case.instance_admin {
        assert!(
            res.status.is_success(),
            "{op} failed for instance admin: {} {}",
            res.status,
            res.text()
        );
    } else {
        assert_eq!(
            res.status.as_u16(),
            403,
            "{op} must deny non-admin org founder: {}",
            res.text()
        );
    }
    case.record(op, &res);
    res
}
