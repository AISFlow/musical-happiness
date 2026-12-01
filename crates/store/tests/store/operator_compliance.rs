//! Korean PIPA statutory register immutability, automatic legal logging, PII-free
//! destruction ledger, and personal-space exclusion invariants (SQLite and PostgreSQL).

use fvoci_model::{
    AdminPrivilegeChannel, InstanceRole, OperatorAuditChannel, OperatorAuditOutcome, OrgRole,
    PrivacyDestructionChannel, PrivacyDestructionKind, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    AgeConfirmation, AuditListScope, Erasing, ErasureAudit, ErasureEnd, NewAdminPrivilege,
    NewOperatorAudit, ReconsentInput, RegisterQuery, Signup, SignupStart,
};
use serde_json::json;

use crate::common::{self, TestStore};

const DAY_MS: i64 = 86_400_000;

/// Statutory triggers on `operator_audit_log` prevent arbitrary updates and deletions
/// under 730 days while allowing one-time inspection sign-off and expired pruning.
#[tokio::test]
async fn operator_audit_log_enforces_immutability_and_one_time_inspection() {
    let test = common::setup().await;
    let admin = common::user(&test, "auditor").await;
    let now = 2_000_000_000_000_i64;

    let audit_id = test
        .record_operator_audit(&NewOperatorAudit {
            actor_user_id: Some(&admin),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: "127.0.0.1",
            user_agent: "test-agent",
            action: "search_users",
            subject_user_id: None,
            target_org_id: None,
            reason: "PIPA Art 35 lookup",
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({"resultCount": 1}),
            created_at: now,
        })
        .await
        .expect("audit recorded");

    assert!(
        test.execute_unchecked(&format!(
            "UPDATE operator_audit_log SET reason = 'tampered' WHERE id = '{audit_id}'"
        ))
        .await
        .is_err(),
        "tampering with operator_audit_log.reason must be blocked by trigger"
    );
    assert!(
        test.execute_unchecked(&format!(
            "DELETE FROM operator_audit_log WHERE id = '{audit_id}'"
        ))
        .await
        .is_err(),
        "deleting a recent operator_audit_log row (< 730d) must be blocked by trigger"
    );

    let inspect_entry = NewOperatorAudit {
        actor_user_id: Some(&admin),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "127.0.0.1",
        user_agent: "test-agent",
        action: "inspect_audit_log",
        subject_user_id: None,
        target_org_id: None,
        reason: "Monthly PIPA safety inspection",
        outcome: OperatorAuditOutcome::Succeeded,
        detail: json!({"upToId": audit_id}),
        created_at: now + 1000,
    };
    let inspected = test
        .inspect_operator_audit(&admin, &audit_id, now + 1000, &inspect_entry)
        .await
        .expect("first inspection succeeds");
    assert_eq!(inspected.inspected_count, 1);

    assert!(
        test.execute_unchecked(&format!(
            "UPDATE operator_audit_log SET inspected_at = {} WHERE id = '{audit_id}'",
            time_sql(now + 2000)
        ))
        .await
        .is_err(),
        "overwriting an already-inspected operator_audit_log row must be blocked"
    );

    let old_audit_id = test
        .record_operator_audit(&NewOperatorAudit {
            actor_user_id: Some(&admin),
            actor_channel: OperatorAuditChannel::UnixSocket,
            client_ip: "",
            user_agent: "",
            action: "reconcile_files",
            subject_user_id: None,
            target_org_id: None,
            reason: "historical check",
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({}),
            created_at: 1_000_000_000_000,
        })
        .await
        .expect("old audit inserted");
    test.execute_unchecked(&format!(
        "DELETE FROM operator_audit_log WHERE id = '{old_audit_id}'"
    ))
    .await
    .expect("deleting an expired (> 730d) operator_audit_log row is permitted");
    test.teardown().await;
}

/// Statutory triggers on `admin_privilege_log` and `privacy_destruction_log` block all
/// updates and deletions under 1,095 days (3 years) while allowing post-retention pruning.
#[tokio::test]
async fn privilege_and_destruction_logs_enforce_three_year_immutability() {
    let test = common::setup().await;
    let admin = common::user(&test, "auditor2").await;
    let now = 2_000_000_000_000_i64;

    let priv_recent = new_id();
    test.execute_unchecked(&format!(
        "INSERT INTO admin_privilege_log (id, actor_user_id, actor_channel, target_user_id, \
         granted, reason, client_ip, created_at) VALUES ('{priv_recent}', '{admin}', 'web_admin', \
         '{admin}', true, 'grant test', '127.0.0.1', {})",
        time_sql(now)
    ))
    .await
    .expect("recent privilege row inserted");
    assert!(
        test.execute_unchecked(&format!(
            "UPDATE admin_privilege_log SET reason = 'edited' WHERE id = '{priv_recent}'"
        ))
        .await
        .is_err(),
        "UPDATE on admin_privilege_log must be blocked"
    );
    assert!(
        test.execute_unchecked(&format!(
            "DELETE FROM admin_privilege_log WHERE id = '{priv_recent}'"
        ))
        .await
        .is_err(),
        "DELETE < 1095d on admin_privilege_log must be blocked"
    );
    let priv_old = new_id();
    test.execute_unchecked(&format!(
        "INSERT INTO admin_privilege_log (id, actor_user_id, actor_channel, target_user_id, \
         granted, reason, client_ip, created_at) VALUES ('{priv_old}', '{admin}', 'bootstrap', \
         '{admin}', true, 'old bootstrap', '', {})",
        time_sql(1_000_000_000_000)
    ))
    .await
    .expect("old privilege row inserted");
    test.execute_unchecked(&format!(
        "DELETE FROM admin_privilege_log WHERE id = '{priv_old}'"
    ))
    .await
    .expect("DELETE >= 1095d on admin_privilege_log is permitted");

    let dest_recent = new_id();
    test.execute_unchecked(&format!(
        "INSERT INTO privacy_destruction_log (id, subject_ref, kind, actor_channel, \
         actor_user_id, reason, destroyed_items, created_at) VALUES ('{dest_recent}', \
         'sha256:abc', 'account_erased_grace', 'housekeeping', NULL, 'grace elapsed', \
         '{{\"profile\":true}}', {})",
        time_sql(now)
    ))
    .await
    .expect("recent destruction row inserted");
    assert!(
        test.execute_unchecked(&format!(
            "UPDATE privacy_destruction_log SET reason = 'edited' WHERE id = '{dest_recent}'"
        ))
        .await
        .is_err(),
        "UPDATE on privacy_destruction_log must be blocked"
    );
    assert!(
        test.execute_unchecked(&format!(
            "DELETE FROM privacy_destruction_log WHERE id = '{dest_recent}'"
        ))
        .await
        .is_err(),
        "DELETE < 1095d on privacy_destruction_log must be blocked"
    );
    let dest_old = new_id();
    test.execute_unchecked(&format!(
        "INSERT INTO privacy_destruction_log (id, subject_ref, kind, actor_channel, \
         actor_user_id, reason, destroyed_items, created_at) VALUES ('{dest_old}', \
         'sha256:old', 'expired_signup_purged', 'housekeeping', NULL, 'old signup', \
         '{{\"signup\":true}}', {})",
        time_sql(1_000_000_000_000)
    ))
    .await
    .expect("old destruction row inserted");
    test.execute_unchecked(&format!(
        "DELETE FROM privacy_destruction_log WHERE id = '{dest_old}'"
    ))
    .await
    .expect("DELETE >= 1095d on privacy_destruction_log is permitted");
    test.teardown().await;
}

async fn setup_founder_and_target(test: &TestStore, now: i64) -> (String, String) {
    let admin1 = common::user(test, "founder_admin").await;
    let admin2 = common::user(test, "target_secret_person").await;
    test.execute_unchecked(&format!(
        "UPDATE users SET is_admin = true WHERE id = '{admin1}'"
    ))
    .await
    .expect("founder is admin");
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{admin1}'",
        OrgRole::Admin.as_str()
    ))
    .await
    .expect("founder is org admin");
    test.set_user_admin_with_audit(
        &admin2,
        InstanceRole::Administrator,
        &admin1,
        "promoted for PIPA audit",
        "10.0.0.5",
    )
    .await
    .expect("promoted admin2");
    test.record_reconsent(
        &admin2,
        ReconsentInput {
            terms_version: Some("2026-01"),
            privacy_version: Some("2026-01"),
            age_confirmation: AgeConfirmation::Confirmed,
            now,
        },
    )
    .await
    .expect("consent recorded");
    (admin1, admin2)
}

async fn erase_every_org_and_finish(test: &TestStore, actor_id: &str, target_id: &str, now: i64) {
    test.system()
        .begin_account_erasure(target_id, now, Erasing::AtOnce)
        .await
        .expect("erasure started");
    for org_id in test
        .organizations_of_account(target_id)
        .await
        .expect("account orgs")
    {
        test.for_org(&org_id)
            .expect("org handle")
            .erase_account_from_organization(target_id, Erasing::AtOnce)
            .await
            .expect("erased from org");
    }
    let ended = test
        .system()
        .finish_account_erasure_with_audit(
            target_id,
            now + 10,
            ErasureAudit {
                kind: PrivacyDestructionKind::AccountErasedOperator,
                actor_channel: PrivacyDestructionChannel::WebAdmin,
                actor_user_id: Some(actor_id),
                reason: "PIPA Art 36 erasure request",
                personal_space_destroyed: false,
            },
        )
        .await
        .expect("erasure finished");
    assert_eq!(ended, ErasureEnd::Erased, "erasure should finish cleanly");
}

/// Admin privilege changes, expired signup purges, and account erasures automatically
/// write immutable legal registers with zero raw PII in `privacy_destruction_log`.
#[tokio::test]
async fn privilege_and_destruction_registers_log_automatically_without_pii() {
    let test = common::setup().await;
    let now = 1_800_000_000_000_i64;
    let (admin1, admin2) = setup_founder_and_target(&test, now).await;

    let expired_signup = Signup {
        id: new_id(),
        username: "secret_signup_user".to_owned(),
        email: "secret.signup@example.test".to_owned(),
        custom_name: String::new(),
        password_hash: "hash".to_owned(),
        language: "ko".to_owned(),
        start: SignupStart::Organization("SecretOrg".to_owned()),
        browser_hash: String::new(),
        terms_version: Some("2026-01".to_owned()),
        privacy_version: Some("2026-01".to_owned()),
        consented_at: Some(now - 8 * DAY_MS),
        created_at: now - 8 * DAY_MS,
        expires_at: now - DAY_MS,
    };
    test.create_signup(&expired_signup, None, now - 8 * DAY_MS)
        .await
        .expect("expired signup stored");
    assert_eq!(test.remove_ended_signups(now).await.expect("purged"), 1);

    erase_every_org_and_finish(&test, &admin1, &admin2, now).await;

    let priv_page = test
        .list_admin_privileges(RegisterQuery::default())
        .await
        .expect("privilege log listed");
    assert!(
        priv_page.entries.iter().any(|e| e.target_user_id == admin2
            && e.granted
            && e.actor_channel == AdminPrivilegeChannel::WebAdmin
            && e.client_ip == "10.0.0.5"),
        "grant logged: {:?}",
        priv_page.entries
    );
    assert!(
        priv_page.entries.iter().any(|e| e.target_user_id == admin2
            && !e.granted
            && e.actor_channel == AdminPrivilegeChannel::Erasure),
        "erasure admin revocation logged: {:?}",
        priv_page.entries
    );

    let dest_page = test
        .list_privacy_destructions(RegisterQuery::default())
        .await
        .expect("destruction log listed");
    assert!(dest_page.entries.len() >= 2, "{:?}", dest_page.entries);
    let serialized = serde_json::to_string(&dest_page).expect("json");
    for pii in [
        "secret_signup_user",
        "secret.signup@example.test",
        "target_secret_person",
        "target_secret_person@example.com",
    ] {
        assert!(
            !serialized.contains(pii),
            "PII {pii:?} leaked: {serialized}"
        );
    }
    let erasure_entry = dest_page
        .entries
        .iter()
        .find(|e| e.kind == PrivacyDestructionKind::AccountErasedOperator)
        .expect("operator erasure entry present");
    assert!(erasure_entry.subject_ref.starts_with("sha256:"));
    assert_eq!(erasure_entry.destroyed_items["consents"], json!(1));

    let audit_page = test
        .list_operator_audit(RegisterQuery::default(), AuditListScope::UninspectedOnly)
        .await
        .expect("audit list");
    assert_eq!(audit_page.entries, []);

    let _ = NewAdminPrivilege {
        actor_user_id: Some(&admin1),
        actor_channel: AdminPrivilegeChannel::Bootstrap,
        target_user_id: &admin1,
        change: fvoci_store::PrivilegeChange::Grant,
        reason: "smoke",
        client_ip: "",
        created_at: now,
    };
    test.teardown().await;
}

/// Operator overview, operator user search, and `PersonalDataPackage` strictly exclude
/// personal spaces (`kind = 'personal'`), diaries, and customer content.
#[tokio::test]
async fn operator_queries_and_package_exclude_personal_spaces() {
    let test = common::setup().await;
    let now = 1_850_000_000_000_i64;
    let user_id = common::user(&test, "kim_subject").await;

    let all_workspaces = test
        .workspaces_of_user(&user_id, fvoci_store::Making::with_password())
        .await
        .expect("workspaces");
    let personal_ws = all_workspaces
        .iter()
        .find(|w| w.kind == fvoci_model::OrgKind::Personal)
        .expect("user has a personal space");
    let personal_org_id = personal_ws.org_id.clone();
    let personal_ws_id = personal_ws.id.clone();
    test.execute_unchecked(&format!(
        "UPDATE organizations SET name = 'PRIVATE_PERSONAL_SPACE' WHERE id = '{personal_org_id}'"
    ))
    .await
    .expect("label personal org");
    test.execute_unchecked(&format!(
        "UPDATE workspaces SET name = 'PRIVATE_DIARY_WS' WHERE id = '{personal_ws_id}'"
    ))
    .await
    .expect("label personal ws");

    let overview = test.operator_overview().await.expect("overview");
    assert_eq!(overview.shared_organization_count, 1);

    let search = test
        .operator_search_users("KIM_SUBJECT", 20)
        .await
        .expect("search by username");
    assert_eq!(search.len(), 1);
    let search_json = serde_json::to_string(&search).expect("json");
    assert!(!search_json.contains(&personal_org_id), "{search_json}");
    assert!(
        !search_json.contains("PRIVATE_PERSONAL_SPACE"),
        "{search_json}"
    );

    let by_id = test
        .operator_search_users(&user_id, 20)
        .await
        .expect("search by UUID");
    assert_eq!(by_id.len(), 1);
    let nul_results = test
        .operator_search_users("kim\0", 20)
        .await
        .expect("NUL search safe");
    assert_eq!(nul_results, []);

    let package = test
        .personal_data_package(&user_id, now)
        .await
        .expect("package");
    let pkg_json = serde_json::to_string(&package).expect("json");
    assert!(!pkg_json.contains(&personal_org_id), "{pkg_json}");
    assert!(!pkg_json.contains(&personal_ws_id), "{pkg_json}");
    assert!(!pkg_json.contains("PRIVATE_PERSONAL_SPACE"), "{pkg_json}");
    assert!(!pkg_json.contains("PRIVATE_DIARY_WS"), "{pkg_json}");
    assert_eq!(package.organizations.len(), 1);
    assert_eq!(package.organizations[0].id, test.org_id);
    test.teardown().await;
}
