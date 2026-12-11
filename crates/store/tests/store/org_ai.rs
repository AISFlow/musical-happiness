//! An organization's settings of the AI assistant: off until an administrator sets
//! them, set by an administrator alone, recorded without the key, and the
//! organization's alone.

use fvoci_model::{AuditAction, OrgRole};
use fvoci_store::{
    ApiKeyChange, AuditPlace, OrgAiChange, OrgAiSettings, Paging, StoreError, Tenant,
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

#[tokio::test]
async fn destination_change_with_stored_key_refuses_keep() {
    let test = common::setup().await;
    let admin = member(&test, "admin", OrgRole::Admin).await;
    let initial = OrgAiChange {
        enabled: true,
        provider: fvoci_model::AiProvider::OpenaiCompatible,
        base_url: Some("https://first.example.com/v1".to_owned()),
        model: "gpt-4o".to_owned(),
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
            Ok(fvoci_store::OrgAiWriteOutcome::KeyRequiredForDestinationChange)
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
            Ok(fvoci_store::OrgAiWriteOutcome::KeyRequiredForDestinationChange)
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
