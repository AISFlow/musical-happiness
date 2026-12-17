//! The secret modules of an organization: off until the server's operator switches one
//! on, by the system's handle alone; an organization's own handle cannot, whatever it
//! asks, and a personal space or the system's organization never has one.

use fvoci_model::accounting_data::OperatorSecretModulesRequest;
use fvoci_model::{OperatorAuditChannel, OperatorAuditOutcome};
use fvoci_store::NewOperatorAudit;
use serde_json::json;

use crate::common;

fn audit(actor: &str) -> NewOperatorAudit<'_> {
    NewOperatorAudit {
        actor_user_id: Some(actor),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "127.0.0.1",
        user_agent: "test",
        action: "set_secret_modules",
        subject_user_id: None,
        target_org_id: None,
        reason: "research pilot",
        outcome: OperatorAuditOutcome::Succeeded,
        detail: json!({}).into(),
        created_at: 1_800_000_000_000,
    }
}

/// The switch of the accounting data module to on.
fn on() -> OperatorSecretModulesRequest {
    OperatorSecretModulesRequest {
        secret_accounting_enabled: true,
        reason: "research pilot".to_owned(),
    }
}

#[tokio::test]
async fn only_the_operator_switches_a_secret_module_of_a_shared_organization() {
    let test = common::setup().await;
    assert!(
        !test
            .secret_accounting_enabled()
            .await
            .expect("off at first")
    );
    for statement in [
        format!(
            "UPDATE organizations SET secret_accounting_enabled = true WHERE id = '{}'",
            test.org_id
        ),
        "UPDATE organizations SET secret_accounting_enabled = true".to_owned(),
    ] {
        let refused = test
            .execute_unchecked(&statement)
            .await
            .expect_err("an organization cannot switch its own module");
        assert!(
            refused.to_string().contains("only the operator"),
            "{refused}"
        );
    }
    assert!(!test.secret_accounting_enabled().await.expect("still off"));

    let actor = common::user(&test, "operator").await;
    let system = test.system();
    let switched = system
        .switch_secret_modules(&test.org_id, &on(), &audit(&actor))
        .await
        .expect("the operator switches it");
    let modules = switched.expect("a shared organization is switchable");
    assert!(modules.secret_accounting_enabled);
    assert!(test.secret_accounting_enabled().await.expect("on now"));
    // Off again by the organization's own handle is refused as well.
    let refused = test
        .execute_unchecked("UPDATE organizations SET secret_accounting_enabled = false")
        .await
        .expect_err("nor off");
    assert!(
        refused.to_string().contains("only the operator"),
        "{refused}"
    );
    let details = system
        .texts_unchecked(
            "SELECT CAST(detail AS TEXT) FROM operator_audit_log \
             WHERE action = 'set_secret_modules'",
        )
        .await
        .expect("the switch is recorded");
    let [detail] = &details[..] else {
        panic!("one record of the switch: {details:?}");
    };
    let detail: serde_json::Value = serde_json::from_str(detail).expect("JSON");
    assert_eq!(
        detail["secretAccountingEnabled"],
        json!({ "before": false, "after": true })
    );
}

#[tokio::test]
async fn a_personal_space_never_has_a_secret_module() {
    let test = common::setup().await;
    let user = common::user(&test, "owner").await;
    let query = format!("SELECT CAST(id AS TEXT) FROM organizations WHERE owner_id = '{user}'");
    let found = test.system().texts_unchecked(&query).await.expect("read");
    let [own] = &found[..] else {
        panic!("one space of {user}");
    };
    let switched = test
        .system()
        .switch_secret_modules(own, &on(), &audit(&user))
        .await
        .expect("asked");
    assert_eq!(switched, None, "no module in a space");
    let refused = test
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET secret_accounting_enabled = true WHERE id = '{own}'"
        ))
        .await
        .expect_err("the check refuses a personal space even to the system");
    assert!(
        refused
            .to_string()
            .contains("organizations_secret_modules_of_shared"),
        "{refused}"
    );
}
