//! An organization's settings of the AI assistant: off until an administrator sets
//! them, set by an administrator alone, recorded without the key, and the
//! organization's alone.

use fvoci_model::{AuditAction, OrgRole};
use fvoci_store::{
    ApiKeyChange, AuditPlace, OrgAiChange, OrgAiSave, OrgAiSettings, Paging, StoreError, Tenant,
};

use crate::common::{self, TestStore};

/// A user of the test's organization with the role in it.
async fn member(test: &TestStore, username: &str, role: OrgRole) -> String {
    let user_id = common::user(test, username).await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{user_id}'",
        role.as_str()
    ))
    .await
    .expect("the user has the role in the organization");
    user_id
}

/// The records of the organization's settings of the assistant, as their `detail`.
async fn ai_records(test: &TestStore) -> Vec<String> {
    let every = Paging {
        page: 0,
        per_page: std::num::NonZeroU32::new(1000).expect("a page size"),
    };
    test.audit_records(AuditPlace::Organization, every)
        .await
        .expect("the organization's records")
        .into_iter()
        .filter(|record| record.action == AuditAction::OrgAiUpdated)
        .map(|record| record.detail.unwrap_or_default())
        .collect()
}

fn with_key(sealed: &str) -> OrgAiChange {
    OrgAiChange {
        enabled: true,
        model: "claude-opus-5-5".to_owned(),
        api_key: ApiKeyChange::Set {
            sealed: sealed.to_owned(),
            hint: "…wxyz".to_owned(),
        },
        ..OrgAiChange::default()
    }
}

#[tokio::test]
async fn an_organization_has_the_assistant_off_until_it_is_set() {
    let test = common::setup().await;
    let settings = test.org_ai_settings().await.expect("read");
    assert_eq!(settings, OrgAiSettings::default());
    assert!(!settings.enabled, "off by default");
    assert_eq!(settings.sealed_api_key, None);
}

#[tokio::test]
async fn an_administrator_sets_the_assistant_and_the_log_names_what_changed_alone() {
    let test = common::setup().await;
    let admin = member(&test, "admin", OrgRole::Admin).await;

    let stored = test
        .put_org_ai_settings(&with_key("v1.sealed-text"), &admin)
        .await
        .expect("stored")
        .into_saved()
        .expect("saved");
    assert!(stored.enabled);
    assert_eq!(stored.model, "claude-opus-5-5");
    assert_eq!(stored.sealed_api_key.as_deref(), Some("v1.sealed-text"));
    assert_eq!(stored.key_hint, "…wxyz");
    assert_eq!(stored.updated_by.as_deref(), Some(admin.as_str()));
    assert_eq!(test.org_ai_settings().await.expect("read"), stored);

    // The key stays when it is not given, and a change that changes nothing writes no
    // record.
    let keep = OrgAiChange {
        api_key: ApiKeyChange::Keep,
        ..with_key("")
    };
    let kept = test
        .put_org_ai_settings(&keep, &admin)
        .await
        .expect("stored")
        .into_saved()
        .expect("saved");
    assert_eq!(kept.sealed_api_key.as_deref(), Some("v1.sealed-text"));
    let cleared = OrgAiChange {
        enabled: false,
        model: String::new(),
        api_key: ApiKeyChange::Clear,
        ..OrgAiChange::default()
    };
    let cleared = test
        .put_org_ai_settings(&cleared, &admin)
        .await
        .expect("stored")
        .into_saved()
        .expect("saved");
    assert_eq!(cleared.sealed_api_key, None);
    assert_eq!(cleared.key_hint, "", "no hint without a key");

    let records = ai_records(&test).await;
    assert_eq!(records.len(), 2, "one record for each change: {records:?}");
    assert!(
        records.contains(&"enabled,model,key_set".to_owned()),
        "{records:?}"
    );
    assert!(
        records.contains(&"enabled,model,key_cleared".to_owned()),
        "{records:?}"
    );
    for detail in &records {
        assert!(
            !detail.contains("sealed") && !detail.contains("wxyz"),
            "{detail}"
        );
    }
}

#[tokio::test]
async fn a_member_who_administers_nothing_sets_nothing() {
    let test = common::setup().await;
    let member = member(&test, "member", OrgRole::Member).await;
    let refused = test.put_org_ai_settings(&with_key("v1.x"), &member).await;
    assert!(
        matches!(refused, Err(StoreError::NotFound { .. })),
        "{refused:?}"
    );
    assert_eq!(
        test.org_ai_settings().await.expect("read"),
        OrgAiSettings::default()
    );
    assert_eq!(ai_records(&test).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_settings_of_one_organization_are_not_another_ones() {
    let test = common::setup().await;
    let admin = member(&test, "admin", OrgRole::Admin).await;
    test.put_org_ai_settings(&with_key("v1.ours"), &admin)
        .await
        .expect("stored");
    let (other_org, _) = common::organization(&test.scoped(Tenant::Unset), "the other").await;
    let theirs = test.for_org(&other_org).expect("an identifier");
    assert_eq!(
        theirs.org_ai_settings().await.expect("read"),
        OrgAiSettings::default(),
        "the other organization sees none of ours"
    );
    let refused = theirs
        .put_org_ai_settings(&with_key("v1.theirs"), &admin)
        .await;
    assert!(refused.is_err(), "our administrator administers theirs not");
    assert_eq!(
        test.org_ai_settings()
            .await
            .expect("read")
            .sealed_api_key
            .as_deref(),
        Some("v1.ours")
    );
}

#[tokio::test]
async fn every_provider_and_base_url_check_constraint_is_enforced() {
    let test = common::setup().await;
    let admin = member(&test, "admin", OrgRole::Admin).await;

    for (provider, base_url, model) in [
        (fvoci_model::AiProvider::Openai, None, "gpt-4o"),
        (fvoci_model::AiProvider::Gemini, None, "gemini-2.5-flash"),
        (fvoci_model::AiProvider::Openrouter, None, "openai/gpt-4o"),
        (
            fvoci_model::AiProvider::OpenaiCompatible,
            Some("https://llm.example.com/v1"),
            "Qwen/Qwen2.5-72B-Instruct",
        ),
    ] {
        let change = OrgAiChange {
            enabled: true,
            provider,
            base_url: base_url.map(str::to_owned),
            model: model.to_owned(),
            api_key: ApiKeyChange::Set {
                sealed: "v1.sealed-provider".to_owned(),
                hint: "…1234".to_owned(),
            },
            ..OrgAiChange::default()
        };
        let stored = test
            .put_org_ai_settings(&change, &admin)
            .await
            .unwrap_or_else(|e| panic!("provider {provider}: {e}"))
            .into_saved()
            .expect("saved");
        assert_eq!(stored.provider, provider);
        assert_eq!(stored.base_url.as_deref(), base_url);
        assert_eq!(stored.model, model);
    }

    // CHECK constraint rejects openai_compatible without base_url and preset with base_url.
    let missing_url = test
        .execute_unchecked(
            "UPDATE org_ai_settings SET provider = 'openai_compatible', base_url = NULL",
        )
        .await;
    assert!(missing_url.is_err(), "openai_compatible requires base_url");
    let extra_url = test
        .execute_unchecked(
            "UPDATE org_ai_settings SET provider = 'openai', base_url = 'https://api.openai.com/v1'",
        )
        .await;
    assert!(extra_url.is_err(), "preset provider forbids base_url");
    let unknown = test
        .execute_unchecked("UPDATE org_ai_settings SET provider = 'unknown', base_url = NULL")
        .await;
    assert!(unknown.is_err(), "unknown provider refused");
}

fn opencode_audit<'a>(
    actor: &'a str,
    target_org_id: &'a str,
    action: &'static str,
) -> fvoci_store::NewOperatorAudit<'a> {
    fvoci_store::NewOperatorAudit {
        actor_user_id: Some(actor),
        actor_channel: fvoci_model::OperatorAuditChannel::WebAdmin,
        client_ip: "127.0.0.1",
        user_agent: "test",
        action,
        subject_user_id: None,
        target_org_id: Some(target_org_id),
        reason: "written approval check",
        outcome: fvoci_model::OperatorAuditOutcome::Succeeded,
        detail: serde_json::json!({}),
        created_at: 1_800_000_000_000,
    }
}

#[tokio::test]
async fn opencode_trigger_allows_instance_org_and_refuses_unapproved_org() {
    use fvoci_model::AiProvider;
    use fvoci_model::ai::OpencodePlan;
    use fvoci_store::SYSTEM_ORG_ID;

    let test = common::setup().await;
    let instance_admin = member(&test, "inst_admin", OrgRole::Admin).await;
    let instance_org_id = test.tenant().org_id().expect("instance org");
    assert_eq!(
        test.instance_organization()
            .await
            .expect("instance")
            .as_deref(),
        Some(instance_org_id.as_str())
    );

    let op_view = test
        .operator_opencode_approval(&instance_org_id)
        .await
        .expect("read")
        .expect("instance org exists");
    assert!(op_view.is_instance_org && op_view.allowed && op_view.approval.is_none());

    let stored = test
        .put_org_ai_settings(
            &OrgAiChange {
                enabled: true,
                provider: AiProvider::Opencode,
                opencode_plan: Some(OpencodePlan::Go),
                model: "glm-5".to_owned(),
                api_key: ApiKeyChange::Set {
                    sealed: "v1.sealed-inst-oc".to_owned(),
                    hint: "…9999".to_owned(),
                },
                ..OrgAiChange::default()
            },
            &instance_admin,
        )
        .await
        .expect("instance org may use opencode")
        .into_saved()
        .expect("saved");
    assert_eq!(stored.provider, AiProvider::Opencode);
    assert_eq!(stored.opencode_plan, Some(OpencodePlan::Go));
    assert!(
        test.execute_unchecked("UPDATE org_ai_settings SET opencode_plan = NULL")
            .await
            .is_err(),
        "opencode requires opencode_plan"
    );

    let unset = test.scoped(Tenant::Unset);
    let (other_org_id, _) = common::organization(&unset, "Customer Org").await;
    let other = test.for_org(&other_org_id).expect("other org");
    let other_admin = common::user(&other, "other_admin").await;
    other
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{other_admin}'"
        ))
        .await
        .expect("make admin");

    assert_eq!(
        other
            .put_org_ai_settings(
                &OrgAiChange {
                    enabled: true,
                    provider: AiProvider::Opencode,
                    opencode_plan: Some(OpencodePlan::PayAsYouGo),
                    model: "gpt-5".to_owned(),
                    ..OrgAiChange::default()
                },
                &other_admin,
            )
            .await
            .expect("refused, not failed"),
        OrgAiSave::ProviderNotAllowed,
        "unapproved org refused"
    );
    assert!(
        other
            .execute_unchecked(
                "INSERT INTO org_opencode_approvals (reference, approved_on, recorded_at) \
                 VALUES ('forged', CURRENT_DATE, now())",
            )
            .await
            .is_err(),
        "only operator system path writes approvals"
    );
    assert!(
        test.operator_opencode_approval(SYSTEM_ORG_ID)
            .await
            .expect("read")
            .is_none()
    );
}

fn opencode_change(
    plan: fvoci_model::ai::OpencodePlan,
    model: &str,
    sealed: Option<&str>,
) -> OrgAiChange {
    OrgAiChange {
        enabled: true,
        provider: fvoci_model::AiProvider::Opencode,
        opencode_plan: Some(plan),
        model: model.to_owned(),
        api_key: match sealed {
            Some(s) => ApiKeyChange::Set {
                sealed: s.to_owned(),
                hint: "…7777".to_owned(),
            },
            None => ApiKeyChange::Keep,
        },
        ..OrgAiChange::default()
    }
}

#[tokio::test]
async fn opencode_approvals_enforce_expiry_and_atomic_withdrawal() {
    use fvoci_model::AiProvider;
    use fvoci_model::ai::{OpencodePlan, ValidatedOpencodeApproval};
    use fvoci_store::OpencodeApprovalOutcome;

    let test = common::setup().await;
    let operator_id = member(&test, "op_admin", OrgRole::Admin).await;
    let unset = test.scoped(Tenant::Unset);
    let (other_org_id, _) = common::organization(&unset, "Customer Org").await;
    let other = test.for_org(&other_org_id).expect("other org");
    let other_admin = common::user(&other, "other_admin").await;
    other
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{other_admin}'"
        ))
        .await
        .expect("make admin");

    let expired = test
        .put_opencode_approval(
            &other_org_id,
            &ValidatedOpencodeApproval {
                reference: "Old letter #1".to_owned(),
                approved_on: "2020-01-01".to_owned(),
                expires_on: Some("2020-12-31".to_owned()),
                reason: "backdated expired approval".to_owned(),
            },
            Some(&operator_id),
            &opencode_audit(&operator_id, &other_org_id, "set_opencode_approval"),
        )
        .await
        .expect("stored expired approval");
    assert!(matches!(
        expired,
        OpencodeApprovalOutcome::Updated(ref view) if !view.allowed
    ));
    assert_eq!(
        other
            .put_org_ai_settings(
                &opencode_change(OpencodePlan::PayAsYouGo, "gpt-5", None),
                &other_admin
            )
            .await
            .expect("refused, not failed"),
        OrgAiSave::ProviderNotAllowed,
        "expired approval refused"
    );

    let active = test
        .put_opencode_approval(
            &other_org_id,
            &ValidatedOpencodeApproval {
                reference: "OpenCode Written Approval #2026-99".to_owned(),
                approved_on: "2026-01-01".to_owned(),
                expires_on: Some("2099-12-31".to_owned()),
                reason: "signed letter received".to_owned(),
            },
            Some(&operator_id),
            &opencode_audit(&operator_id, &other_org_id, "set_opencode_approval"),
        )
        .await
        .expect("stored active approval");
    assert!(matches!(
        active,
        OpencodeApprovalOutcome::Updated(ref view) if view.allowed
    ));
    let own_row = other
        .org_opencode_approval()
        .await
        .expect("read")
        .expect("row present");
    assert_eq!(own_row.reference, "OpenCode Written Approval #2026-99");
    assert!(own_row.active);

    other
        .put_org_ai_settings(
            &opencode_change(
                OpencodePlan::PayAsYouGo,
                "gpt-5",
                Some("v1.sealed-approved-oc"),
            ),
            &other_admin,
        )
        .await
        .expect("approved org saves opencode");

    let withdrawn = test
        .withdraw_opencode_approval(
            &other_org_id,
            &opencode_audit(&operator_id, &other_org_id, "withdraw_opencode_approval"),
        )
        .await
        .expect("withdrawn");
    assert!(matches!(
        withdrawn,
        OpencodeApprovalOutcome::Updated(ref view) if !view.allowed && view.approval.is_none()
    ));
    let after_ai = other.org_ai_settings().await.expect("read ai");
    assert!(!after_ai.enabled && after_ai.provider == AiProvider::Anthropic);
    assert!(after_ai.opencode_plan.is_none() && after_ai.sealed_api_key.is_none());
}

#[tokio::test]
async fn destination_change_with_stored_key_refuses_keep() {
    let test = common::setup().await;
    let admin = member(&test, "admin", OrgRole::Admin).await;
    let initial = OrgAiChange {
        enabled: true,
        provider: fvoci_model::AiProvider::OpenaiCompatible,
        base_url: Some("https://first.example.com/v1".to_owned()),
        model: "gpt-4o".to_owned(),
        opencode_plan: None,
        api_key: ApiKeyChange::Set {
            sealed: "v1.sealed-first".to_owned(),
            hint: "…1111".to_owned(),
        },
    };
    test.put_org_ai_settings(&initial, &admin)
        .await
        .expect("saved initial")
        .into_saved()
        .expect("initial saved");

    // Changing only the model on the same destination keeps the stored key.
    let same_dest = OrgAiChange {
        model: "gpt-4o-mini".to_owned(),
        api_key: ApiKeyChange::Keep,
        ..initial.clone()
    };
    let kept = test
        .put_org_ai_settings(&same_dest, &admin)
        .await
        .expect("same destination")
        .into_saved()
        .expect("same destination keeps key");
    assert_eq!(kept.sealed_api_key.as_deref(), Some("v1.sealed-first"));

    // Changing base_url while keeping the stored key must be refused.
    let moved_url = OrgAiChange {
        base_url: Some("https://second.example.com/v1".to_owned()),
        api_key: ApiKeyChange::Keep,
        ..same_dest.clone()
    };
    let moved_res = test.put_org_ai_settings(&moved_url, &admin).await;
    assert!(
        matches!(
            moved_res,
            Ok(fvoci_store::OrgAiSave::KeyRequiredForDestinationChange)
        ),
        "expected KeyRequiredForDestinationChange on base_url change, got {moved_res:?}"
    );

    // Changing provider while keeping the stored key must be refused.
    let moved_provider = OrgAiChange {
        provider: fvoci_model::AiProvider::Openai,
        base_url: None,
        api_key: ApiKeyChange::Keep,
        ..same_dest.clone()
    };
    let prov_res = test.put_org_ai_settings(&moved_provider, &admin).await;
    assert!(
        matches!(
            prov_res,
            Ok(fvoci_store::OrgAiSave::KeyRequiredForDestinationChange)
        ),
        "expected KeyRequiredForDestinationChange on provider change, got {prov_res:?}"
    );

    // Explicitly clearing or replacing the key allows changing destination.
    let cleared = OrgAiChange {
        api_key: ApiKeyChange::Clear,
        ..moved_provider
    };
    let saved = test
        .put_org_ai_settings(&cleared, &admin)
        .await
        .expect("clear on destination change")
        .into_saved()
        .expect("destination change with clear succeeds");
    assert_eq!(saved.provider, fvoci_model::AiProvider::Openai);
    assert_eq!(saved.sealed_api_key, None);
}

/// A second shared organization with an administrator: its id, its store, the admin.
async fn customer(
    test: &TestStore,
    name: &str,
    admin: &str,
) -> (String, fvoci_store::Store, String) {
    let (org_id, _) = common::organization(&test.scoped(Tenant::Unset), name).await;
    let store = test.for_org(&org_id).expect("the organization");
    let admin_id = common::user(&store, admin).await;
    store
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{admin_id}'"
        ))
        .await
        .expect("make admin");
    (org_id, store, admin_id)
}

/// Records an active written approval for `org_id` as `operator_id`.
async fn approve(test: &TestStore, operator_id: &str, org_id: &str) {
    let outcome = test
        .put_opencode_approval(
            org_id,
            &fvoci_model::ai::ValidatedOpencodeApproval {
                reference: "OpenCode Letter #7".to_owned(),
                approved_on: "2026-01-01".to_owned(),
                expires_on: Some("2099-12-31".to_owned()),
                reason: "signed letter received".to_owned(),
            },
            Some(operator_id),
            &opencode_audit(operator_id, org_id, "set_opencode_approval"),
        )
        .await
        .expect("approved");
    assert!(
        matches!(
            outcome,
            fvoci_store::OpencodeApprovalOutcome::Updated(ref view) if view.allowed
        ),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn erasing_an_approved_organization_erases_its_approval() {
    let test = common::setup().await;
    let operator_id = member(&test, "op_admin", OrgRole::Admin).await;
    let (approved_id, approved, approved_admin) = customer(&test, "Approved Co", "ap_admin").await;
    let (rival_id, rival, _) = customer(&test, "Rival Co", "rival_admin").await;
    approve(&test, &operator_id, &approved_id).await;
    approve(&test, &operator_id, &rival_id).await;

    assert!(
        rival
            .execute_unchecked("DELETE FROM org_opencode_approvals")
            .await
            .is_err(),
        "a tenant removes no approval of a live organization"
    );
    let erased = approved
        .delete_organization_immediately(&approved_admin, test.now_millis())
        .await
        .expect("a statutory erasure is not rolled back by the approval");
    assert!(matches!(erased, fvoci_store::OrgErasureOutcome::Erased(_)));
    assert!(
        test.operator_opencode_approval(&approved_id)
            .await
            .expect("read")
            .is_none()
    );
    let kept = test
        .operator_opencode_approval(&rival_id)
        .await
        .expect("read")
        .expect("the rival is there");
    assert!(kept.allowed && kept.approval.is_some(), "{kept:?}");
}

#[tokio::test]
async fn the_instance_exemption_is_not_passed_on_when_its_organization_is_erased() {
    use fvoci_model::ai::OpencodePlan;

    let test = common::setup().await;
    let instance_admin = member(&test, "inst_admin", OrgRole::Admin).await;
    let (next_id, next, next_admin) = customer(&test, "Next Co", "next_admin").await;
    assert!(test.is_instance_own_organization().await.expect("read"));
    assert!(!next.is_instance_own_organization().await.expect("read"));

    let erased = test
        .delete_organization_immediately(&instance_admin, test.now_millis())
        .await
        .expect("the instance's organization is erased");
    assert!(matches!(erased, fvoci_store::OrgErasureOutcome::Erased(_)));
    // The oldest live shared organization is now the next one: it inherits nothing.
    assert_eq!(
        test.instance_organization().await.expect("read").as_deref(),
        Some(next_id.as_str())
    );
    assert!(!next.is_instance_own_organization().await.expect("read"));
    let view = test
        .operator_opencode_approval(&next_id)
        .await
        .expect("read")
        .expect("a live shared organization");
    assert!(!view.is_instance_org && !view.allowed, "{view:?}");
    assert_eq!(
        next.put_org_ai_settings(
            &opencode_change(OpencodePlan::Go, "glm-5", Some("v1.sealed-next")),
            &next_admin
        )
        .await
        .expect("refused, not failed"),
        OrgAiSave::ProviderNotAllowed
    );
    // The schema draws the same line for a write that goes past the store.
    next.put_org_ai_settings(&with_key("v1.sealed-anthropic"), &next_admin)
        .await
        .expect("saved")
        .into_saved()
        .expect("anthropic is anyone's");
    assert!(
        next.execute_unchecked(
            "UPDATE org_ai_settings SET provider = 'opencode', opencode_plan = 'go'"
        )
        .await
        .is_err(),
        "the trigger refuses the organization after the instance's"
    );
}

#[tokio::test]
async fn a_save_after_a_withdrawal_is_refused_and_each_request_checks_again() {
    use fvoci_model::ai::OpencodePlan;

    let test = common::setup().await;
    let operator_id = member(&test, "op_admin", OrgRole::Admin).await;
    let (org_id, org, admin) = customer(&test, "Racing Co", "race_admin").await;
    assert!(!org.opencode_dispatch_allowed().await.expect("read"));
    approve(&test, &operator_id, &org_id).await;
    org.put_org_ai_settings(
        &opencode_change(OpencodePlan::Go, "glm-5", Some("v1.sealed-oc")),
        &admin,
    )
    .await
    .expect("saved")
    .into_saved()
    .expect("an approved organization saves OpenCode");
    assert!(org.opencode_dispatch_allowed().await.expect("read"));

    // A plan is not a destination: the key stays with another plan of OpenCode.
    let replanned = org
        .put_org_ai_settings(
            &opencode_change(OpencodePlan::PayAsYouGo, "glm-5", None),
            &admin,
        )
        .await
        .expect("saved")
        .into_saved()
        .expect("the plan changes");
    assert!(replanned.sealed_api_key.is_some());

    test.withdraw_opencode_approval(
        &org_id,
        &opencode_audit(&operator_id, &org_id, "withdraw_opencode_approval"),
    )
    .await
    .expect("withdrawn");
    assert!(!org.opencode_dispatch_allowed().await.expect("read"));
    assert_eq!(
        org.put_org_ai_settings(
            &opencode_change(OpencodePlan::Go, "glm-5", Some("v1.sealed-again")),
            &admin
        )
        .await
        .expect("refused, not failed"),
        OrgAiSave::ProviderNotAllowed
    );
}
