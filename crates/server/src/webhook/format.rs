//! Encodes a [`WebhookEvent`] for an endpoint's [`WebhookPayloadFormat`].
//!
//! Every preset carries only the identifiers and metadata on [`WebhookEvent`]: no card
//! title, comment body, email address, or personal space ever appears in a delivery.

use fvoci_model::{WebhookEvent, WebhookPayload, WebhookPayloadFormat};
use serde::Serialize;

/// Discord embed accent colors by event category.
const COLOR_CREATED: u32 = 0x002E_7D32;
const COLOR_UPDATED: u32 = 0x0015_65C0;
const COLOR_DELETED: u32 = 0x00C6_2828;
const COLOR_TEST: u32 = 0x0054_6E7A;

/// Encodes `event` as JSON in the wire format requested by `format`.
///
/// # Errors
///
/// Returns any JSON serialization error from `serde_json`.
pub fn encode_payload(
    format: WebhookPayloadFormat,
    event: &WebhookEvent,
) -> Result<Vec<u8>, serde_json::Error> {
    match format {
        WebhookPayloadFormat::Fvoci => serde_json::to_vec(event),
        WebhookPayloadFormat::Slack => serde_json::to_vec(&build_slack_message(event)),
        WebhookPayloadFormat::Discord => serde_json::to_vec(&build_discord_message(event)),
    }
}

/// Summary fields derived strictly from [`WebhookEvent`] identifiers and metadata.
struct EventSummary {
    event_type: &'static str,
    title: &'static str,
    color: u32,
    fields: Vec<(&'static str, String)>,
}

fn summarize(event: &WebhookEvent) -> EventSummary {
    let (event_type, title, color) = payload_heading(&event.payload);
    let mut fields = vec![
        ("Event", event_type.to_owned()),
        ("Organization", event.organization_id.clone()),
    ];
    if let Some(workspace_id) = &event.workspace_id {
        fields.push(("Workspace", workspace_id.clone()));
    }
    push_payload_fields(&event.payload, &mut fields);
    if let Some(actor_id) = &event.actor_id {
        fields.push(("Actor", actor_id.clone()));
    }
    EventSummary {
        event_type,
        title,
        color,
        fields,
    }
}

fn payload_heading(payload: &WebhookPayload) -> (&'static str, &'static str, u32) {
    match payload {
        WebhookPayload::CardCreated(_) => ("card.created", "Card created", COLOR_CREATED),
        WebhookPayload::CardUpdated(_) => ("card.updated", "Card updated", COLOR_UPDATED),
        WebhookPayload::CardDeleted(_) => ("card.deleted", "Card deleted", COLOR_DELETED),
        WebhookPayload::CommentAdded(_) => ("comment.added", "Comment added", COLOR_UPDATED),
        WebhookPayload::FormSubmitted(_) => ("form.submitted", "Form submitted", COLOR_CREATED),
        WebhookPayload::MemberJoined(_) => ("member.joined", "Member joined", COLOR_CREATED),
        WebhookPayload::MemberLeft(_) => ("member.left", "Member left", COLOR_DELETED),
        WebhookPayload::WebhookTest(_) => ("webhook.test", "Webhook test", COLOR_TEST),
    }
}

fn push_payload_fields(payload: &WebhookPayload, fields: &mut Vec<(&'static str, String)>) {
    match payload {
        WebhookPayload::CardCreated(card)
        | WebhookPayload::CardUpdated(card)
        | WebhookPayload::CardDeleted(card) => {
            fields.push(("Board", card.board_id.clone()));
            fields.push(("Card", card.card_id.clone()));
        }
        WebhookPayload::CommentAdded(comment) => {
            fields.push(("Board", comment.board_id.clone()));
            fields.push(("Card", comment.card_id.clone()));
            fields.push(("Comment", comment.comment_id.clone()));
        }
        WebhookPayload::FormSubmitted(submission) => {
            fields.push(("Board", submission.board_id.clone()));
            fields.push(("Form", submission.form_id.clone()));
            fields.push(("Card", submission.card_id.clone()));
        }
        WebhookPayload::MemberJoined(member) | WebhookPayload::MemberLeft(member) => {
            fields.push(("User", member.user_id.clone()));
            if let Some(role) = member.role {
                fields.push(("Role", role.as_str().to_owned()));
            }
        }
        WebhookPayload::WebhookTest(_) => {}
    }
}

fn iso_timestamp(millis: i64) -> Option<String> {
    jiff::Timestamp::from_millisecond(millis)
        .ok()
        .map(|ts| ts.to_string())
}

fn escape_slack_mrkdwn(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '`' => out.push('\''),
            _ => out.push(ch),
        }
    }
    out
}

/// Top-level Slack Incoming Webhook payload using Block Kit.
#[derive(Debug, Serialize)]
struct SlackMessage {
    text: String,
    blocks: Vec<SlackBlock>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SlackBlock {
    Header { text: SlackPlainText },
    Section { fields: Vec<SlackMrkdwnText> },
    Context { elements: Vec<SlackMrkdwnText> },
}

#[derive(Debug, Serialize)]
struct SlackPlainText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: String,
    emoji: bool,
}

#[derive(Debug, Serialize)]
struct SlackMrkdwnText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: String,
}

fn build_slack_message(event: &WebhookEvent) -> SlackMessage {
    let summary = summarize(event);
    let fallback = format!("[fvoci] {} ({})", summary.title, summary.event_type);
    let header = SlackBlock::Header {
        text: SlackPlainText {
            kind: "plain_text",
            text: format!("fvoci: {}", summary.title),
            emoji: false,
        },
    };
    let section_fields = summary
        .fields
        .into_iter()
        .map(|(label, value)| SlackMrkdwnText {
            kind: "mrkdwn",
            text: format!("*{label}*\n`{}`", escape_slack_mrkdwn(&value)),
        })
        .collect();
    let context_line = match iso_timestamp(event.created_at) {
        Some(ts) => format!("Event ID `{}` · {ts}", escape_slack_mrkdwn(&event.id)),
        None => format!("Event ID `{}`", escape_slack_mrkdwn(&event.id)),
    };
    let context = SlackBlock::Context {
        elements: vec![SlackMrkdwnText {
            kind: "mrkdwn",
            text: context_line,
        }],
    };
    SlackMessage {
        text: fallback,
        blocks: vec![
            header,
            SlackBlock::Section {
                fields: section_fields,
            },
            context,
        ],
    }
}

/// Top-level Discord Webhook payload using an Embed and empty `allowed_mentions`.
#[derive(Debug, Serialize)]
struct DiscordMessage {
    content: String,
    allowed_mentions: DiscordAllowedMentions,
    embeds: Vec<DiscordEmbed>,
}

#[derive(Debug, Serialize)]
struct DiscordAllowedMentions {
    parse: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct DiscordEmbed {
    title: String,
    description: String,
    color: u32,
    fields: Vec<DiscordEmbedField>,
    footer: DiscordEmbedFooter,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp: Option<String>,
}

#[derive(Debug, Serialize)]
struct DiscordEmbedField {
    name: &'static str,
    value: String,
    inline: bool,
}

#[derive(Debug, Serialize)]
struct DiscordEmbedFooter {
    text: String,
}

fn build_discord_message(event: &WebhookEvent) -> DiscordMessage {
    let summary = summarize(event);
    let fields = summary
        .fields
        .into_iter()
        .map(|(name, value)| DiscordEmbedField {
            name,
            value: format!("`{}`", value.replace('`', "'")),
            inline: true,
        })
        .collect();
    DiscordMessage {
        content: format!("[fvoci] {} (`{}`)", summary.title, summary.event_type),
        allowed_mentions: DiscordAllowedMentions { parse: Vec::new() },
        embeds: vec![DiscordEmbed {
            title: format!("fvoci: {}", summary.title),
            description: format!("Event `{}`", summary.event_type),
            color: summary.color,
            fields,
            footer: DiscordEmbedFooter {
                text: format!("fvoci · event {}", event.id),
            },
            timestamp: iso_timestamp(event.created_at),
        }],
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::{
        OrgRole, WebhookCard, WebhookComment, WebhookFormSubmission, WebhookMember, WebhookTest,
    };
    use serde_json::Value;

    use super::*;

    fn sample_event(payload: WebhookPayload) -> WebhookEvent {
        WebhookEvent {
            id: "evt-1".to_owned(),
            created_at: 1_767_225_600_000,
            organization_id: "org-1".to_owned(),
            workspace_id: Some("ws-1".to_owned()),
            actor_id: Some("user-1".to_owned()),
            payload,
        }
    }

    #[test]
    fn fvoci_preset_emits_standard_event_envelope() {
        let event = sample_event(WebhookPayload::CardCreated(WebhookCard {
            board_id: "board-1".to_owned(),
            card_id: "card-1".to_owned(),
        }));
        let bytes = encode_payload(WebhookPayloadFormat::Fvoci, &event).expect("json");
        let parsed: WebhookEvent = serde_json::from_slice(&bytes).expect("round-trip");
        assert_eq!(parsed, event);
    }

    fn all_payloads() -> [WebhookPayload; 8] {
        [
            WebhookPayload::CardCreated(WebhookCard {
                board_id: "b1".into(),
                card_id: "c1".into(),
            }),
            WebhookPayload::CardUpdated(WebhookCard {
                board_id: "b1".into(),
                card_id: "c1".into(),
            }),
            WebhookPayload::CardDeleted(WebhookCard {
                board_id: "b1".into(),
                card_id: "c1".into(),
            }),
            WebhookPayload::CommentAdded(WebhookComment {
                board_id: "b1".into(),
                card_id: "c1".into(),
                comment_id: "cm1".into(),
            }),
            WebhookPayload::FormSubmitted(WebhookFormSubmission {
                board_id: "b1".into(),
                form_id: "f1".into(),
                card_id: "c1".into(),
            }),
            WebhookPayload::MemberJoined(WebhookMember {
                user_id: "u2".into(),
                role: Some(OrgRole::Admin),
            }),
            WebhookPayload::MemberLeft(WebhookMember {
                user_id: "u2".into(),
                role: None,
            }),
            WebhookPayload::WebhookTest(WebhookTest {}),
        ]
    }

    #[test]
    fn slack_preset_formats_block_kit_for_every_event_variant() {
        for payload in all_payloads() {
            let event = sample_event(payload);
            let bytes = encode_payload(WebhookPayloadFormat::Slack, &event).expect("slack json");
            let doc: Value = serde_json::from_slice(&bytes).expect("valid json");
            assert!(
                doc["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("[fvoci]"))
            );
            let blocks = doc["blocks"].as_array().expect("blocks array");
            assert_eq!(blocks.len(), 3);
            assert_eq!(blocks[0]["type"], "header");
            assert_eq!(blocks[1]["type"], "section");
            assert!(
                blocks[1]["fields"]
                    .as_array()
                    .is_some_and(|f| !f.is_empty() && f.len() <= 10)
            );
            assert_eq!(blocks[2]["type"], "context");
            let context_text = blocks[2]["elements"][0]["text"].as_str().expect("context");
            assert!(context_text.contains("evt-1"));
            assert!(context_text.contains("2026-01-01T00:00:00Z"));
        }
    }

    #[test]
    fn discord_preset_formats_embed_and_disables_mentions_for_every_event_variant() {
        for payload in all_payloads() {
            let is_comment = matches!(payload, WebhookPayload::CommentAdded(_));
            let event = sample_event(payload);
            let bytes =
                encode_payload(WebhookPayloadFormat::Discord, &event).expect("discord json");
            let doc: Value = serde_json::from_slice(&bytes).expect("valid json");
            assert!(
                doc["content"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("[fvoci] "))
            );
            assert_eq!(doc["allowed_mentions"]["parse"], serde_json::json!([]));
            let embeds = doc["embeds"].as_array().expect("embeds array");
            assert_eq!(embeds.len(), 1);
            assert!(
                embeds[0]["title"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("fvoci: "))
            );
            assert_eq!(embeds[0]["timestamp"], "2026-01-01T00:00:00Z");
            assert_eq!(embeds[0]["footer"]["text"], "fvoci · event evt-1");
            let fields = embeds[0]["fields"].as_array().expect("fields");
            assert!(
                !fields.is_empty() && fields.len() <= 25,
                "discord embed field bounds"
            );
            if is_comment {
                assert_eq!(doc["content"], "[fvoci] Comment added (`comment.added`)");
                assert_eq!(embeds[0]["title"], "fvoci: Comment added");
                assert_eq!(embeds[0]["color"], COLOR_UPDATED);
                assert!(
                    fields
                        .iter()
                        .any(|f| f["name"] == "Comment" && f["value"] == "`cm1`")
                );
            }
        }
    }

    #[test]
    fn slack_mrkdwn_escapes_special_characters() {
        assert_eq!(escape_slack_mrkdwn("a&b<c>d`e"), "a&amp;b&lt;c&gt;d'e");
    }
}
