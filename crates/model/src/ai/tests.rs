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
            model: None,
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
