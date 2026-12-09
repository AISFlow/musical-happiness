//! Parity cases for Wave 27A: Trash purge/empty + WebDAV trash, PIPA Art. 35 portable
//! export, disposable org hard-purge (`deleteOrganization`), signup valve/waitlist, and
//! zero-script native feedback.

use fvoci_model::dav::DavWriteGuard;
use serde_json::json;

use super::{Case, PASSWORD, TestServer, service};
use crate::common::UNKNOWN_ID;

/// Exercises container + WebDAV Trash purge/empty/restore before `actions::exercise`
/// leaves its private trashed-board fixture behind for cross-org verification.
pub(super) async fn exercise_trash(case: &mut Case, server: &TestServer) {
    let make_board = async |title: &str| {
        let res = case
            .client
            .post(
                &format!("/w/{}/boards", case.workspace),
                &json!({"title": title, "visibility": "private"}),
            )
            .await;
        res.check_created();
        res.value()["id"].as_str().expect("board id").to_owned()
    };
    let to_purge = make_board(&format!("{} purge board", case.label)).await;
    let to_empty = make_board(&format!("{} empty board", case.label)).await;
    case.identifiers.push(to_purge.clone());
    case.identifiers.push(to_empty.clone());
    for id in [&to_purge, &to_empty] {
        case.client
            .delete(&format!("/w/{}/containers/{id}", case.workspace))
            .await
            .check_no_content();
    }
    case.run(
        "purgeDeletedContainer",
        &[("containerId", &to_purge)],
        json!({}),
    )
    .await;
    case.run("emptyWorkspaceTrash", &[], json!({})).await;

    let store = server
        .app
        .store()
        .for_org(&case.org)
        .expect("organization scope");
    let root = store
        .ensure_workspace_root(&case.workspace, &case.user)
        .await
        .expect("workspace DAV root");
    let node = store
        .create_dav_collection(
            &root.id,
            "parity-trash-folder",
            &case.user,
            None,
            &[],
            &DavWriteGuard::default(),
        )
        .await
        .expect("DAV collection");
    case.identifiers.push(node.id.clone());
    store
        .delete_dav_node(&node.id, &case.user, &DavWriteGuard::default())
        .await
        .expect("soft-delete DAV collection");
    case.present("getDeletedDavNodes", &[], &node.id).await;
    case.run("restoreDeletedDavNode", &[("nodeId", &node.id)], json!({}))
        .await;
    store
        .delete_dav_node(&node.id, &case.user, &DavWriteGuard::default())
        .await
        .expect("re-soft-delete DAV collection");
    case.run("purgeDeletedDavNode", &[("nodeId", &node.id)], json!({}))
        .await;
}

/// Exercises `deleteOrganization`, `exportMyPersonalData`, `submitFeedback`,
/// `joinWaitlist`, and the 6 operator signup-valve/waitlist/feedback operations while
/// step-up confirmation is active and `PASSWORD` is still current.
pub(super) async fn exercise_valve_and_export(case: &mut Case, server: &TestServer) {
    let disposable_name = format!("{} disposable", case.label);
    let created = case
        .client
        .post("/org", &json!({"name": disposable_name}))
        .await;
    created.check_created();
    let disposable_org_id = created.value()["orgId"]
        .as_str()
        .expect("disposable org id")
        .to_owned();
    case.identifiers.push(disposable_org_id.clone());
    case.run(
        "deleteOrganization",
        &[("orgId", &disposable_org_id)],
        json!({"name": disposable_name, "password": PASSWORD}),
    )
    .await;

    case.run("exportMyPersonalData", &[], json!({})).await;

    let fb = case
        .run(
            "submitFeedback",
            &[],
            json!({
                "category": "feature",
                "summary": format!("{} parity feedback", case.label),
                "message": "Zero-script native feedback check."
            }),
        )
        .await
        .value();
    let feedback_id = case.remember(&fb, "id");

    server
        .app
        .store()
        .execute_unchecked("UPDATE instance SET signup_valve = 'waitlist' WHERE id = 1")
        .await
        .expect("enable waitlist for joinWaitlist check");
    let joined = server
        .anonymous()
        .post(
            "/waitlist",
            &json!({
                "email": format!("{}-waitlist@example.test", case.label),
                "acceptedPrivacy": true
            }),
        )
        .await;
    server
        .app
        .store()
        .execute_unchecked("UPDATE instance SET signup_valve = 'open' WHERE id = 1")
        .await
        .expect("restore open signup valve");
    assert_eq!(joined.status.as_u16(), 202, "{}", joined.text());
    case.record("joinWaitlist", &joined);

    service::send_operator_case(case, "operatorGetSignupValve", &[], &json!({})).await;
    service::send_operator_case(
        case,
        "operatorSetSignupValve",
        &[],
        &json!({"valve": "open", "reason": "parity valve check"}),
    )
    .await;
    let listed_waitlist =
        service::send_operator_case(case, "operatorListWaitlist", &[], &json!({})).await;
    let entry_id = if case.instance_admin {
        listed_waitlist.value()["entries"][0]["id"]
            .as_str()
            .unwrap_or(UNKNOWN_ID)
            .to_owned()
    } else {
        UNKNOWN_ID.to_owned()
    };
    service::send_operator_case(
        case,
        "operatorEraseWaitlistEntry",
        &[("waitlistEntryId", &entry_id)],
        &json!({"reason": "parity waitlist erase"}),
    )
    .await;
    service::send_operator_case(case, "operatorListFeedback", &[], &json!({})).await;
    service::send_operator_case(
        case,
        "operatorDeleteFeedback",
        &[("feedbackId", &feedback_id)],
        &json!({"reason": "parity feedback delete"}),
    )
    .await;
}
