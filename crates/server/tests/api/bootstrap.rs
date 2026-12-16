//! API integration tests for single-snapshot `GET /api/v1/users/me/bootstrap`.

use fvoci_model::{IssuedApiToken, UserSettings};
use fvoci_store::{SuspensionAction, SuspensionOutcome};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{PASSWORD, Setup, TEST_WORKSPACE_ID};
use crate::request_wall_perf::{install_counter, settle};

#[tokio::test]
async fn unauthenticated_bootstrap_returns_401() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    ts.anonymous()
        .get("/users/me/bootstrap")
        .await
        .check_status(StatusCode::UNAUTHORIZED);
    ts.teardown().await;
}

#[tokio::test]
async fn personal_api_token_cannot_call_bootstrap() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let issued: IssuedApiToken = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({"name": "bot", "scope": "read", "workspaceIds": [TEST_WORKSPACE_ID]}),
        )
        .await
        .created_json();
    let refused = ts
        .client_with_token(&issued.token)
        .get("/users/me/bootstrap")
        .await;
    refused.check_status(StatusCode::FORBIDDEN);
    assert_eq!(refused.error_reason(), "token_forbidden_endpoint");
    ts.teardown().await;
}

#[tokio::test]
async fn bootstrap_matches_individual_endpoints_in_one_checkout() {
    let ts = Setup::local_mode()
        .configure(|config| config.trash_retention_days = 45)
        .start()
        .await
        .init_basic()
        .await;

    // Customize user settings so parity checks non-default preferences.
    ts.client
        .patch(
            "/users/me/settings",
            &json!({
                "theme": "dark",
                "density": "compact",
                "language": "ko",
                "timeZone": "Asia/Seoul",
                "weekStart": "monday",
                "hourCycle": "h23"
            }),
        )
        .await
        .check_ok();

    let me: Value = ts.client.get("/users/me").await.ok_json();
    let workspaces: Value = ts.client.get("/users/me/workspaces").await.ok_json();
    let settings: Value = ts.client.get("/users/me/settings").await.ok_json();
    let client_config: Value = ts.client.get("/client-config").await.ok_json();

    let bootstrap: Value = ts.client.get("/users/me/bootstrap").await.ok_json();
    assert_eq!(bootstrap["me"], me, "me parity");
    assert_eq!(bootstrap["workspaces"], workspaces, "workspaces parity");
    assert_eq!(bootstrap["settings"], settings, "settings parity");
    assert_eq!(
        bootstrap["trashRetentionDays"], client_config["trashRetentionDays"],
        "trashRetentionDays parity"
    );
    assert_eq!(bootstrap["trashRetentionDays"], 45);

    // Verify single-checkout steady-state efficiency vs the 4 legacy boot endpoints.
    settle(&ts).await;
    let counter = install_counter(&ts);
    ts.client.get("/users/me").await.check_ok();

    counter.reset();
    ts.client.get("/users/me").await.check_ok();
    ts.client.get("/users/me/workspaces").await.check_ok();
    ts.client.get("/users/me/settings").await.check_ok();
    ts.client.get("/client-config").await.check_ok();
    let legacy_total = counter.total();

    counter.reset();
    ts.client.get("/users/me/bootstrap").await.check_ok();
    let bootstrap_total = counter.total();

    assert!(
        bootstrap_total <= 1,
        "warm /users/me/bootstrap should use at most 1 DB checkout, got {bootstrap_total}"
    );
    assert!(
        bootstrap_total < legacy_total,
        "bootstrap ({bootstrap_total}) must use fewer checkouts than 4 legacy boot endpoints ({legacy_total})"
    );

    ts.teardown().await;
}

#[tokio::test]
async fn suspended_user_gets_200_with_empty_workspaces_and_default_settings() {
    let ts = Setup::local_mode()
        .configure(|config| config.trash_retention_days = 60)
        .start()
        .await
        .init_basic()
        .await;

    // Set non-default settings before suspension so we prove defaults are returned while suspended.
    ts.client2
        .patch(
            "/users/me/settings",
            &json!({"theme": "dark", "density": "compact"}),
        )
        .await
        .check_ok();

    let user2 = ts
        .app
        .store()
        .get_user_by_username("user2")
        .await
        .expect("user2");
    let outcome = ts
        .app
        .store()
        .operator_set_processing_suspended(
            &user2.id,
            SuspensionAction::Suspend { reason: "review" },
            fvoci_server::auth::now_millis(),
            None,
        )
        .await
        .expect("suspend user2");
    assert!(matches!(outcome, SuspensionOutcome::Applied(_)));

    let fresh = ts.login("user2", PASSWORD).await;
    fresh.get("/users/me/workspaces").await.check_forbidden();
    let me: Value = fresh.get("/users/me").await.ok_json();
    assert!(
        me["processingSuspendedAt"].is_number(),
        "suspended user must carry processingSuspendedAt"
    );

    let bootstrap: Value = fresh.get("/users/me/bootstrap").await.ok_json();
    assert_eq!(bootstrap["me"], me, "suspended me parity");
    assert_eq!(
        bootstrap["workspaces"],
        json!([]),
        "suspended user receives empty workspaces"
    );
    assert_eq!(
        bootstrap["settings"],
        serde_json::to_value(UserSettings::default()).expect("default settings json"),
        "suspended user receives default settings"
    );
    assert_eq!(bootstrap["trashRetentionDays"], 60);

    ts.teardown().await;
}
