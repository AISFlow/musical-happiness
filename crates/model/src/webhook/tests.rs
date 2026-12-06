use super::*;

#[test]
fn every_event_type_reads_back_from_its_word_and_serializes_as_it() {
    for kind in WebhookEventType::ALL {
        assert_eq!(kind.as_str().parse::<WebhookEventType>(), Ok(kind));
        assert_eq!(
            serde_json::to_value(kind).expect("a word"),
            serde_json::json!(kind.as_str())
        );
    }
    assert!("webhook.test".parse::<WebhookEventType>().is_err());
}

#[test]
fn every_payload_format_reads_back_from_its_word_and_defaults_to_fvoci() {
    assert_eq!(WebhookPayloadFormat::default(), WebhookPayloadFormat::Fvoci);
    for format in WebhookPayloadFormat::ALL {
        assert_eq!(format.as_str().parse::<WebhookPayloadFormat>(), Ok(format));
        assert_eq!(
            serde_json::to_value(format).expect("a word"),
            serde_json::json!(format.as_str())
        );
    }
    assert!("teams".parse::<WebhookPayloadFormat>().is_err());
}

#[test]
fn an_event_is_posted_with_its_type_and_data_beside_the_envelope() {
    let event = WebhookEvent {
        id: "e".to_owned(),
        created_at: 1,
        organization_id: "o".to_owned(),
        workspace_id: Some("w".to_owned()),
        actor_id: None,
        payload: WebhookPayload::CommentAdded(WebhookComment {
            board_id: "b".to_owned(),
            card_id: "c".to_owned(),
            comment_id: "m".to_owned(),
        }),
    };
    let value = serde_json::to_value(&event).expect("an event");
    assert_eq!(value["type"], "comment.added");
    assert_eq!(value["data"]["commentId"], "m");
    assert_eq!(value["actorId"], serde_json::Value::Null);
    let back: WebhookEvent = serde_json::from_value(value).expect("it reads back");
    assert_eq!(back, event);
}

#[test]
fn every_event_type_is_a_type_of_the_log_and_so_is_a_test() {
    for kind in WebhookEventType::ALL {
        let logged: WebhookDeliveryType =
            serde_json::from_value(serde_json::json!(kind.as_str())).expect("a type");
        assert_eq!(
            serde_json::to_value(logged).ok(),
            Some(serde_json::json!(kind.as_str()))
        );
    }
    let test: WebhookDeliveryType =
        serde_json::from_value(serde_json::json!("webhook.test")).expect("a test");
    assert_eq!(test, WebhookDeliveryType::Test);
}

#[test]
fn a_member_left_out_is_left_as_it_is_and_none_is_null() {
    let patch: WebhookEndpointPatch = serde_json::from_str("{}").expect("nothing");
    assert_eq!(patch, WebhookEndpointPatch::default());
    for member in ["url", "description", "events", "enabled", "payloadFormat"] {
        let body = format!("{{\"{member}\": null}}");
        assert!(
            serde_json::from_str::<WebhookEndpointPatch>(&body).is_err(),
            "{body}"
        );
    }
    let body = r#"{"url": "https://hooks.example/x", "events": ["card.created"]}"#;
    let new: NewWebhookEndpoint = serde_json::from_str(body).expect("an endpoint");
    assert_eq!(new.workspace_id, None);
    assert_eq!(new.payload_format, WebhookPayloadFormat::Fvoci);
    let null_format =
        r#"{"url": "https://hooks.example/x", "events": ["card.created"], "payloadFormat": null}"#;
    assert!(serde_json::from_str::<NewWebhookEndpoint>(null_format).is_err());
    let slack_body = r#"{"url": "https://hooks.example/x", "events": ["card.created"], "payloadFormat": "slack"}"#;
    let slack: NewWebhookEndpoint = serde_json::from_str(slack_body).expect("slack endpoint");
    assert_eq!(slack.payload_format, WebhookPayloadFormat::Slack);
    let body = r#"{"url": "https://hooks.example/x", "events": [], "workspaceId": null}"#;
    assert!(serde_json::from_str::<NewWebhookEndpoint>(body).is_err());
    // Sent, a member left out is left out, not null, and reads back.
    assert!(
        serde_json::to_value(&new)
            .expect("sent")
            .get("workspaceId")
            .is_none()
    );
    let off = WebhookEndpointPatch {
        enabled: Some(false),
        ..WebhookEndpointPatch::default()
    };
    let sent = serde_json::to_value(&off).expect("sent");
    assert_eq!(sent, serde_json::json!({"enabled": false}));
    assert_eq!(
        serde_json::from_value::<WebhookEndpointPatch>(sent).ok(),
        Some(off)
    );
}

#[test]
fn an_issued_endpoint_does_not_print_its_secret() {
    let issued = IssuedWebhookEndpoint {
        endpoint: WebhookEndpoint {
            id: "e".to_owned(),
            workspace_id: None,
            url: "https://hooks.example/x".to_owned(),
            description: String::new(),
            events: vec![WebhookEventType::CardCreated],
            payload_format: WebhookPayloadFormat::Fvoci,
            enabled: true,
            disabled_reason: None,
            failures: 0,
            created_by: None,
            created_at: 1,
            updated_at: 1,
            secret_rotated_at: 1,
        },
        secret: "whsec_not_for_logs".to_owned(),
    };
    let printed = format!("{issued:?}");
    assert!(!printed.contains("whsec_not_for_logs"), "{printed}");
    assert!(printed.contains("hooks.example"), "{printed}");
}

#[test]
fn a_control_character_is_refused_in_the_address_and_the_description() {
    let new = NewWebhookEndpoint {
        url: "https://hooks.example/x\0".to_owned(),
        description: String::new(),
        events: vec![WebhookEventType::CardCreated],
        payload_format: WebhookPayloadFormat::Fvoci,
        workspace_id: None,
    };
    assert!(new.validate().is_err(), "a NUL in the address");
    let at = |url: &str, description: &str| NewWebhookEndpoint {
        url: url.to_owned(),
        description: description.to_owned(),
        ..new.clone()
    };
    assert!(at("https://hooks.example/\u{7}x", "").validate().is_err());
    assert!(at("https://hooks.example/x", "a\0b").validate().is_err());
    assert!(
        at("https://hooks.example/x", "a\u{1b}b")
            .validate()
            .is_err()
    );
    assert!(
        at("https://hooks.example/x", "one\ttwo\nthree")
            .validate()
            .is_ok()
    );
    let patch = WebhookEndpointPatch {
        description: Some("a\0b".to_owned()),
        ..WebhookEndpointPatch::default()
    };
    assert!(patch.validate().is_err());
}

#[test]
fn a_scheme_is_read_in_either_case() {
    let new = |url: &str| NewWebhookEndpoint {
        url: url.to_owned(),
        description: String::new(),
        events: vec![WebhookEventType::CardCreated],
        payload_format: WebhookPayloadFormat::Fvoci,
        workspace_id: None,
    };
    assert!(new("HTTPS://hooks.example/x").validate().is_ok());
    assert!(new("Http://hooks.example/x").validate().is_ok());
    assert!(new("ftp://hooks.example/x").validate().is_err());
    assert!(new("https:/hooks.example/x").validate().is_err());
}

#[test]
fn a_workspace_endpoint_cannot_hear_of_members_and_needs_an_event() {
    let new = NewWebhookEndpoint {
        url: "https://hooks.example/x".to_owned(),
        description: String::new(),
        events: vec![WebhookEventType::MemberJoined],
        payload_format: WebhookPayloadFormat::Fvoci,
        workspace_id: Some("w".to_owned()),
    };
    assert!(new.validate().is_err());
    let none = NewWebhookEndpoint {
        events: Vec::new(),
        workspace_id: None,
        ..new.clone()
    };
    assert!(none.validate().is_err());
    let fine = NewWebhookEndpoint {
        workspace_id: None,
        ..new
    };
    assert!(fine.validate().is_ok());
}
