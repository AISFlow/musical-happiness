//! Unit tests for AI settings, single-block assist, workspace Q&A, and board autofill models.

use super::*;

#[test]
fn a_models_name_and_a_key_are_what_the_provider_and_a_header_take() {
    assert!(is_ai_model_name("claude-opus-5-5"));
    assert!(is_ai_model_name("claude-3.5_x"));
    for refused in [
        "",
        "Claude",
        "-x",
        "claude opus",
        "claude/x",
        "sk-ant-api03-abc",
    ] {
        assert!(!is_ai_model_name(refused), "{refused}");
    }
    assert!(!is_ai_model_name(&"x".repeat(AI_MAX_MODEL_CHARS + 1)));
    assert!(is_ai_api_key("sk-ant-api03-abc_DEF"));
    for refused in ["", "sk ant", "sk-ant\n", "sk-비밀"] {
        assert!(!is_ai_api_key(refused), "{refused:?}");
    }
}

#[test]
fn a_hint_shows_the_last_characters_of_a_long_key_alone() {
    assert_eq!(ai_key_hint("sk-ant-api03-0123456789abcd"), "…abcd");
    assert_eq!(ai_key_hint("short"), "…", "a short key shows nothing");
}

#[test]
fn a_change_is_refused_by_its_members_without_the_key() {
    let change = |model: &str, api_key: Option<&str>, clear_api_key: bool| {
        OrgAiSettingsChange {
            enabled: true,
            model: model.to_owned(),
            api_key: api_key.map(str::to_owned),
            clear_api_key,
            ..OrgAiSettingsChange::default()
        }
        .validate()
    };
    change("", None, false).expect("nothing to refuse");
    change("claude-sonnet-5-5", Some("sk-ant-secret-1"), false).expect("taken");
    change("", None, true).expect("a key cleared");
    for (model, key, clear, member) in [
        ("Claude Opus", None, false, "model"),
        ("", Some(""), false, "apiKey"),
        ("", Some("sk-ant secret"), false, "apiKey"),
        ("", Some("sk-ant-secret-1"), true, "clearApiKey"),
    ] {
        let refused = change(model, key, clear).expect_err(member);
        let said = format!("{refused:?}");
        assert!(said.contains(member), "{said}");
        assert!(!said.contains("sk-ant"), "{said}");
    }
    let shown = format!(
        "{:?} {:?}",
        OrgAiSettingsChange {
            api_key: Some("sk-ant-secret-1".to_owned()),
            ..OrgAiSettingsChange::default()
        },
        OrgAiTestRequest {
            api_key: Some("sk-ant-secret-1".to_owned()),
            ..OrgAiTestRequest::default()
        }
    );
    assert!(!shown.contains("sk-ant"), "{shown}");
}

#[test]
fn a_request_to_the_assistant_names_a_block_and_says_little_of_its_own() {
    let id = crate::new_id();
    let request = |prompt: Option<String>, language: Option<&str>| AiAssistRequest {
        container_id: id.clone(),
        block_id: id.clone(),
        action: AiAction::Summarize,
        prompt,
        language: language.map(str::to_owned),
        include_attachments: true,
        conversation_id: None,
        excerpt: None,
    };
    request(Some("한국어로 짧게".to_owned()), Some("ko"))
        .validate()
        .expect("taken");
    request(None, Some("en-US")).validate().expect("taken");
    request(Some("가".repeat(AI_MAX_PROMPT_CHARS)), None)
        .validate()
        .expect("as long as it may be, in characters");
    for (prompt, language) in [
        (Some("x".repeat(AI_MAX_PROMPT_CHARS + 1)), None),
        (None, Some("")),
        (None, Some("ko; drop")),
        (None, Some("1ko")),
    ] {
        request(prompt, language).validate().expect_err("refused");
    }
    let unnamed = AiAssistRequest {
        container_id: "board".to_owned(),
        ..request(None, None)
    };
    unnamed.validate().expect_err("no identifier");
    let shown = format!("{:?}", request(Some("private words".to_owned()), None));
    assert!(!shown.contains("private words"), "{shown}");
}

#[test]
fn the_wire_names_of_the_kinds() {
    assert_eq!(
        serde_json::to_value(AiKeySource::Operator).expect("JSON"),
        "operator"
    );
    assert_eq!(
        serde_json::to_value(AiTestOutcome::KeyRejected).expect("JSON"),
        "key_rejected"
    );
    let action: AiAction = serde_json::from_value("checklist".into()).expect("an action");
    assert_eq!(action, AiAction::Checklist);
    let quiz: AiAction = serde_json::from_value("quiz".into()).expect("quiz action");
    assert_eq!(quiz, AiAction::Quiz);
    assert_eq!(serde_json::to_value(AiAction::Quiz).expect("JSON"), "quiz");
    let id = crate::new_id();
    let defaulted: AiAssistRequest = serde_json::from_value(serde_json::json!({
        "containerId": id,
        "blockId": id,
        "action": "quiz",
    }))
    .expect("defaulted request");
    assert!(defaulted.include_attachments);
    let excluded: AiAssistRequest = serde_json::from_value(serde_json::json!({
        "containerId": id,
        "blockId": id,
        "action": "summarize",
        "includeAttachments": false,
    }))
    .expect("excluded request");
    assert!(!excluded.include_attachments);
}

#[test]
fn workspace_ask_request_validates_bounds_and_redacts_debug() {
    let valid = WorkspaceAiAskRequest {
        question: "배포 절차는?".to_owned(),
        scope_container_ids: vec![crate::new_id()],
        include_kinds: vec![WorkspaceAiKind::Wiki, WorkspaceAiKind::Board],
        language: Some("ko".to_owned()),
        conversation_id: None,
    };
    valid.validate().expect("valid request");
    let debug = format!("{valid:?}");
    assert!(!debug.contains("배포 절차"), "{debug}");

    let empty = WorkspaceAiAskRequest {
        question: "   ".to_owned(),
        ..WorkspaceAiAskRequest::default()
    };
    assert_eq!(
        empty
            .validate()
            .expect_err("blank question")
            .iter()
            .next()
            .expect("one")
            .pointer,
        "/question"
    );

    let too_long = WorkspaceAiAskRequest {
        question: "가".repeat(AI_WORKSPACE_QUESTION_MAX_CHARS + 1),
        ..WorkspaceAiAskRequest::default()
    };
    too_long.validate().expect_err("question past cap");

    let too_many_scopes = WorkspaceAiAskRequest {
        question: "질문".to_owned(),
        scope_container_ids: (0..=AI_WORKSPACE_SCOPE_CONTAINERS_MAX)
            .map(|_| crate::new_id())
            .collect(),
        ..WorkspaceAiAskRequest::default()
    };
    too_many_scopes.validate().expect_err("scope list past cap");

    // Diary is not a valid includeKinds wire value.
    let diary_kind: Result<WorkspaceAiKind, _> = serde_json::from_value("diary".into());
    assert!(diary_kind.is_err());
    assert_eq!(
        WorkspaceAiKind::from_container_kind(crate::ContainerKind::Diary),
        None
    );
}

#[test]
fn opencode_provider_plans_approvals_and_conversation_ids_validate() {
    assert_eq!(
        "opencode".parse::<AiProvider>().expect("parse"),
        AiProvider::Opencode
    );
    assert_eq!(OpencodePlan::PayAsYouGo.as_str(), "pay_as_you_go");
    assert_eq!(
        OpencodePlan::PayAsYouGo.path_suffix(),
        "/inference/openai/v1"
    );
    assert_eq!(OpencodePlan::Go.as_str(), "go");
    assert_eq!(OpencodePlan::Go.path_suffix(), "/inference/go/openai/v1");

    // OrgAiSettingsChange with opencode requires opencodePlan and model, forbids baseUrl.
    OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::Opencode,
        opencode_plan: Some(OpencodePlan::Go),
        base_url: None,
        model: "glm-5".to_owned(),
        api_key: Some("oc-service-key-1234".to_owned()),
        clear_api_key: false,
    }
    .validate()
    .expect("valid opencode change");

    let missing_plan = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::Opencode,
        opencode_plan: None,
        base_url: None,
        model: "glm-5".to_owned(),
        api_key: None,
        clear_api_key: false,
    }
    .validate()
    .expect_err("opencode requires opencodePlan");
    assert!(format!("{missing_plan:?}").contains("opencodePlan"));

    let extra_plan = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::Openai,
        opencode_plan: Some(OpencodePlan::PayAsYouGo),
        base_url: None,
        model: "gpt-4o".to_owned(),
        api_key: None,
        clear_api_key: false,
    }
    .validate()
    .expect_err("non-opencode forbids opencodePlan");
    assert!(format!("{extra_plan:?}").contains("opencodePlan"));

    // Approval request validation.
    OperatorOpencodeApprovalRequest {
        reference: "OpenCode written approval #2026-42".to_owned(),
        approved_on: "2026-12-01".to_owned(),
        expires_on: Some("2027-12-01".to_owned()),
        reason: "Customer provided signed letter".to_owned(),
    }
    .validate()
    .expect("valid approval");

    let bad_dates = OperatorOpencodeApprovalRequest {
        reference: "Ref".to_owned(),
        approved_on: "2026-12-10".to_owned(),
        expires_on: Some("2026-12-01".to_owned()),
        reason: "Testing".to_owned(),
    }
    .validate()
    .expect_err("expires before approved");
    assert!(format!("{bad_dates:?}").contains("expiresOn"));

    let long_ref = OperatorOpencodeApprovalRequest {
        reference: "x".repeat(OPENCODE_APPROVAL_REFERENCE_MAX_CHARS + 1),
        approved_on: "2026-12-01".to_owned(),
        expires_on: None,
        reason: "Testing".to_owned(),
    }
    .validate()
    .expect_err("reference too long");
    assert!(format!("{long_ref:?}").contains("reference"));

    // Year 0 parses as ISO 8601 and is no year of a PostgreSQL date.
    for (approved_on, expires_on, member) in [
        ("0000-01-01", None, "approvedOn"),
        ("2026-01-01", Some("0000-12-31"), "expiresOn"),
    ] {
        let year_zero = OperatorOpencodeApprovalRequest {
            reference: "Ref".to_owned(),
            approved_on: approved_on.to_owned(),
            expires_on: expires_on.map(str::to_owned),
            reason: "Testing".to_owned(),
        }
        .validate()
        .expect_err("year 0 is refused");
        assert!(format!("{year_zero:?}").contains(member), "{year_zero:?}");
    }

    // Conversation IDs for x-opencode-session.
    assert!(is_ai_conversation_id("abc_123-XYZ"));
    for bad in ["", "bad space", "bad/slash", "bad\nline"] {
        assert!(!is_ai_conversation_id(bad), "{bad:?}");
    }
    assert!(!is_ai_conversation_id(
        &"a".repeat(AI_MAX_CONVERSATION_ID_CHARS + 1)
    ));
}

#[test]
fn openai_model_names_and_providers_follow_their_rules() {
    assert_eq!(AiProvider::default(), AiProvider::Anthropic);
    assert_eq!(
        AiProvider::Openai.preset_base_url(),
        Some("https://api.openai.com/v1")
    );
    assert_eq!(
        AiProvider::Gemini.preset_base_url(),
        Some("https://generativelanguage.googleapis.com/v1beta/openai")
    );
    assert_eq!(
        AiProvider::Openrouter.preset_base_url(),
        Some("https://openrouter.ai/api/v1")
    );
    assert_eq!(AiProvider::Anthropic.preset_base_url(), None);
    assert_eq!(AiProvider::OpenaiCompatible.preset_base_url(), None);

    for ok in [
        "gpt-4o",
        "gpt-4.1-mini",
        "o3-mini",
        "gemini-2.5-flash",
        "openai/gpt-4o",
        "anthropic/claude-3.5-sonnet:beta",
        "Qwen/Qwen2.5-72B-Instruct",
        "llama3.2:latest",
    ] {
        assert!(is_openai_model_name(ok), "{ok}");
        assert!(is_model_name_for(AiProvider::Openai, ok), "{ok}");
    }
    for refused in [
        "",
        "sk-proj-12345",
        "SK-12345",
        "../etc/passwd",
        "foo/../bar",
        "foo//bar",
        "/leading",
        "trailing/",
        "model with space",
        "model?query=1",
        "model#frag",
        "모델",
    ] {
        assert!(!is_openai_model_name(refused), "{refused:?}");
    }
    assert!(!is_openai_model_name(&"a".repeat(AI_MAX_MODEL_CHARS + 1)));

    // Anthropic still enforces the stricter rule.
    assert!(!is_model_name_for(AiProvider::Anthropic, "openai/gpt-4o"));
    assert!(is_model_name_for(AiProvider::Openrouter, "openai/gpt-4o"));

    // Base URL tied to openai_compatible, and model required for non-Anthropic providers.
    OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::OpenaiCompatible,
        base_url: Some("https://llm.example.com/v1".to_owned()),
        model: "Qwen/Qwen2.5-72B-Instruct".to_owned(),
        api_key: Some("sk-custom-12345".to_owned()),
        clear_api_key: false,
        ..OrgAiSettingsChange::default()
    }
    .validate()
    .expect("valid openai_compatible change");

    let missing_url = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::OpenaiCompatible,
        base_url: None,
        model: "gpt-4o".to_owned(),
        api_key: None,
        clear_api_key: false,
        ..OrgAiSettingsChange::default()
    }
    .validate()
    .expect_err("openai_compatible requires baseUrl");
    assert!(format!("{missing_url:?}").contains("baseUrl"));

    let extra_url = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::Openai,
        base_url: Some("https://api.openai.com/v1".to_owned()),
        model: "gpt-4o".to_owned(),
        api_key: None,
        clear_api_key: false,
        ..OrgAiSettingsChange::default()
    }
    .validate()
    .expect_err("preset provider forbids baseUrl");
    assert!(format!("{extra_url:?}").contains("baseUrl"));

    let missing_model = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::Openai,
        base_url: None,
        model: String::new(),
        api_key: None,
        clear_api_key: false,
        ..OrgAiSettingsChange::default()
    }
    .validate()
    .expect_err("non-Anthropic requires model");
    assert!(format!("{missing_model:?}").contains("model"));
}

#[test]
fn board_autofill_request_validates_cards_custom_instruction_and_redacts_debug() {
    let card_id = crate::new_id();
    let ok = BoardAiAutofillRequest {
        card_ids: vec![card_id.clone()],
        property_id: "summary".to_owned(),
        preset: BoardAiAutofillPreset::Summary,
        custom_instruction: None,
        language: Some("ko".to_owned()),
    };
    ok.validate().expect("valid autofill request");

    let custom = BoardAiAutofillRequest {
        card_ids: vec![card_id.clone()],
        property_id: "summary".to_owned(),
        preset: BoardAiAutofillPreset::Custom,
        custom_instruction: Some("비밀 지시문".to_owned()),
        language: None,
    };
    custom.validate().expect("custom with instruction");
    assert!(!format!("{custom:?}").contains("비밀 지시문"));

    let missing_custom = BoardAiAutofillRequest {
        custom_instruction: Some("   ".to_owned()),
        ..custom.clone()
    };
    assert_eq!(
        missing_custom
            .validate()
            .expect_err("custom requires instruction")
            .iter()
            .next()
            .expect("one")
            .pointer,
        "/customInstruction"
    );

    let too_long_custom = BoardAiAutofillRequest {
        custom_instruction: Some("가".repeat(AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS + 1)),
        ..custom
    };
    too_long_custom
        .validate()
        .expect_err("instruction too long");

    let dup = BoardAiAutofillRequest {
        card_ids: vec![card_id.clone(), card_id],
        ..ok.clone()
    };
    dup.validate().expect_err("duplicate card id");

    let too_many = BoardAiAutofillRequest {
        card_ids: (0..=AI_AUTOFILL_MAX_CARDS)
            .map(|_| crate::new_id())
            .collect(),
        ..ok
    };
    too_many.validate().expect_err("card batch past cap");
}

#[test]
fn org_ai_debug_omits_base_url_path_and_test_request_defers_provider_model_syntax() {
    let change = OrgAiSettingsChange {
        enabled: true,
        provider: AiProvider::OpenaiCompatible,
        base_url: Some("https://proxy.example.com/secret-path-token/v1".to_owned()),
        model: "gpt-4o".to_owned(),
        api_key: Some("sk-secret-key".to_owned()),
        clear_api_key: false,
        opencode_plan: None,
    };
    let test_req = OrgAiTestRequest {
        provider: Some(AiProvider::Anthropic),
        base_url: Some("https://proxy.example.com/secret-path-token/v1".to_owned()),
        api_key: Some("sk-secret-key".to_owned()),
        model: Some("Qwen/Qwen2.5-72B-Instruct".to_owned()),
        opencode_plan: None,
    };
    let shown = format!("{change:?} {test_req:?}");
    assert!(!shown.contains("secret-path-token"), "{shown}");
    assert!(!shown.contains("proxy.example.com"), "{shown}");

    OrgAiTestRequest {
        provider: Some(AiProvider::Anthropic),
        base_url: None,
        api_key: None,
        model: Some("Qwen/Qwen2.5-72B-Instruct".to_owned()),
        opencode_plan: None,
    }
    .validate()
    .expect("provider-specific model syntax is checked after effective_provider is resolved");
}
