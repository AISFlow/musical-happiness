//! The webhooks of an organization: the endpoints its administrators register, what is
//! posted to them, and how each delivery went.
//!
//! An event names what happened by identifiers alone: of the organization, the
//! workspace, the board, the card, the comment, the form and the people. That is what
//! an administrator of the organization reads of it through the API (they read no
//! board they are not on); whoever receives it reads more through the API with a token
//! of their own, which shows what that token may read. A person is named only where
//! the organization's member list names them: a guest, or a form's anonymous sender,
//! is no `actorId`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{RefusalReason, Refusals};

/// How many endpoints one organization has at most.
pub const WEBHOOK_ENDPOINTS_PER_ORG: usize = 10;

/// The most characters an endpoint's address has.
pub const WEBHOOK_URL_MAX_CHARS: usize = 2048;

/// The most characters an endpoint's description has.
pub const WEBHOOK_DESCRIPTION_MAX_CHARS: usize = 500;

/// The text every signing secret begins with.
pub const WEBHOOK_SECRET_PREFIX: &str = "whsec_";

/// The header of a delivery that signs it: `t=<unix seconds>,v1=<hex HMAC-SHA256>` of
/// `t`, a full stop, and the body, keyed by the endpoint's secret; for a day after a
/// rotation, a second `v1` keyed by the secret it replaced.
pub const WEBHOOK_SIGNATURE_HEADER: &str = "fvoci-signature";

/// The header of a delivery that names its event: the same in every attempt.
pub const WEBHOOK_EVENT_ID_HEADER: &str = "fvoci-event-id";

/// What an endpoint may be told of: a closed list.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
pub enum WebhookEventType {
    /// A card was made on a board, or came back from the trash.
    #[serde(rename = "card.created")]
    CardCreated,
    /// A card was changed: its title, its values (the column of a view that groups by
    /// one among them), its body, the card it is below. A card moved in the order of a
    /// view alone is not changed, and not told of.
    #[serde(rename = "card.updated")]
    CardUpdated,
    /// A card went to the trash.
    #[serde(rename = "card.deleted")]
    CardDeleted,
    /// A comment was added to a card.
    #[serde(rename = "comment.added")]
    CommentAdded,
    /// A board's public form was sent, and made a card.
    #[serde(rename = "form.submitted")]
    FormSubmitted,
    /// Somebody became a member of the organization.
    #[serde(rename = "member.joined")]
    MemberJoined,
    /// A member left the organization, or was removed from it.
    #[serde(rename = "member.left")]
    MemberLeft,
}

impl WebhookEventType {
    /// Every type, in the order of the declaration.
    pub const ALL: [Self; 7] = [
        Self::CardCreated,
        Self::CardUpdated,
        Self::CardDeleted,
        Self::CommentAdded,
        Self::FormSubmitted,
        Self::MemberJoined,
        Self::MemberLeft,
    ];

    /// The wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CardCreated => "card.created",
            Self::CardUpdated => "card.updated",
            Self::CardDeleted => "card.deleted",
            Self::CommentAdded => "comment.added",
            Self::FormSubmitted => "form.submitted",
            Self::MemberJoined => "member.joined",
            Self::MemberLeft => "member.left",
        }
    }

    /// Whether an endpoint of one workspace hears it: what happens on a board does; what
    /// happens to the organization's members, only an endpoint of the whole of it.
    #[must_use]
    pub const fn is_of_a_workspace(self) -> bool {
        !matches!(self, Self::MemberJoined | Self::MemberLeft)
    }
}

/// A word that is no [`WebhookEventType`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown webhook event type {0:?}")]
pub struct ParseWebhookEventTypeError(pub String);

impl std::str::FromStr for WebhookEventType {
    type Err = ParseWebhookEventTypeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| ParseWebhookEventTypeError(text.to_owned()))
    }
}

/// Why an endpoint is told nothing for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookDisabledReason {
    /// An administrator turned it off.
    Manual,
    /// The server turned it off: too many attempts in a row failed.
    Failing,
}

impl WebhookDisabledReason {
    /// The wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Failing => "failing",
        }
    }
}

/// An endpoint, as its organization's administrators read it: never its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEndpoint {
    /// Its identifier.
    pub id: String,
    /// The workspace whose boards it hears of; `null` for the whole organization, which
    /// also hears of its members.
    pub workspace_id: Option<String>,
    /// Where the events are posted.
    pub url: String,
    /// What it is for, in the administrators' words; empty for nothing.
    pub description: String,
    /// What it is told of.
    pub events: Vec<WebhookEventType>,
    /// Whether it is posted to now.
    pub enabled: bool,
    /// Why it is not, while it is not.
    pub disabled_reason: Option<WebhookDisabledReason>,
    /// How many attempts to post to it failed in a row since the last that did not.
    pub failures: i64,
    /// Who registered it; `null` once that account is gone.
    pub created_by: Option<String>,
    /// When it was registered, in milliseconds since the epoch.
    pub created_at: i64,
    /// When it was last changed.
    pub updated_at: i64,
    /// When its secret was made: at registration, and at each rotation.
    pub secret_rotated_at: i64,
}

/// An endpoint with its signing secret: the one answer that shows the secret, to its
/// registration and to the rotation of its secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IssuedWebhookEndpoint {
    /// The endpoint.
    pub endpoint: WebhookEndpoint,
    /// The secret its deliveries are signed with (`whsec_…`): shown this once. The
    /// receiver keys HMAC-SHA256 by this text, whole.
    pub secret: String,
}

impl std::fmt::Debug for IssuedWebhookEndpoint {
    /// Leaves out the secret: the endpoint tells which it is.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedWebhookEndpoint")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// An endpoint to register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewWebhookEndpoint {
    /// Where to post: `https`, at a public address, unless the server lets its webhooks
    /// reach private addresses.
    #[schema(max_length = 2048)]
    pub url: String,
    /// What it is for.
    #[serde(default)]
    #[schema(max_length = 500)]
    pub description: String,
    /// What to tell it of: at least one.
    pub events: Vec<WebhookEventType>,
    /// The workspace whose boards it is to hear of; left out for the whole organization.
    /// An endpoint of a workspace is told of no member.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::non_null"
    )]
    #[schema(nullable = false)]
    pub workspace_id: Option<String>,
}

impl NewWebhookEndpoint {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: a `url` that is empty, not `http(s)`, or
    /// longer than [`WEBHOOK_URL_MAX_CHARS`], a `description` longer than
    /// [`WEBHOOK_DESCRIPTION_MAX_CHARS`], `events` that are none, and `events` with a
    /// member event on an endpoint of a workspace.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        check_url(&self.url, &mut refused);
        check_description(&self.description, &mut refused);
        check_events(&self.events, &mut refused);
        if self.workspace_id.is_some() && self.events.iter().any(|kind| !kind.is_of_a_workspace()) {
            refused.refuse(
                "events",
                RefusalReason::Invalid,
                "an endpoint of a workspace is told of no member: member events need the \
                 whole organization",
            );
        }
        refused.into_result()
    }
}

/// A change of an endpoint: the members left out stay as they are; none is `null`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookEndpointPatch {
    /// A new address.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::non_null"
    )]
    #[schema(nullable = false, max_length = 2048)]
    pub url: Option<String>,
    /// A new description.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::non_null"
    )]
    #[schema(nullable = false, max_length = 500)]
    pub description: Option<String>,
    /// What to tell it of from now on.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::non_null"
    )]
    #[schema(nullable = false)]
    pub events: Option<Vec<WebhookEventType>>,
    /// `false` stops posting to it; `true` starts again, from now on, and forgets the
    /// failures that turned it off.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::non_null"
    )]
    #[schema(nullable = false)]
    pub enabled: Option<bool>,
}

impl WebhookEndpointPatch {
    /// Checks the members that are there.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused, as [`NewWebhookEndpoint::validate`] does.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Some(url) = &self.url {
            check_url(url, &mut refused);
        }
        if let Some(description) = &self.description {
            check_description(description, &mut refused);
        }
        if let Some(events) = &self.events {
            check_events(events, &mut refused);
        }
        refused.into_result()
    }
}

/// Refuses an address that is empty, too long, not `http` or `https` (a scheme in
/// either case, as a URL's is), or with a blank or a control character in it: what the
/// server allows of it beyond that (`https` alone, public hosts alone) it checks
/// itself.
fn check_url(url: &str, refused: &mut Refusals) {
    let has_scheme = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    let reason = if url.trim().is_empty() {
        Some(RefusalReason::Required)
    } else if url.chars().count() > WEBHOOK_URL_MAX_CHARS {
        Some(RefusalReason::TooLong)
    } else if !(has_scheme("https://") || has_scheme("http://"))
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        Some(RefusalReason::InvalidFormat)
    } else {
        None
    };
    if let Some(reason) = reason {
        refused.refuse(
            "url",
            reason,
            format!("url must be an https address of at most {WEBHOOK_URL_MAX_CHARS} characters"),
        );
    }
}

/// Refuses a description that is too long, or holds a control character but a tab or a
/// line break: a NUL, which no text of the database holds, among them.
fn check_description(description: &str, refused: &mut Refusals) {
    if description.chars().count() > WEBHOOK_DESCRIPTION_MAX_CHARS {
        refused.refuse(
            "description",
            RefusalReason::TooLong,
            format!("description is at most {WEBHOOK_DESCRIPTION_MAX_CHARS} characters"),
        );
    } else if description
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        refused.refuse(
            "description",
            RefusalReason::InvalidCharacters,
            "description holds no control character but a tab or a line break",
        );
    }
}

fn check_events(events: &[WebhookEventType], refused: &mut Refusals) {
    if events.is_empty() {
        refused.refuse(
            "events",
            RefusalReason::Required,
            "events names at least one type",
        );
    }
}

mod event;

pub use event::{
    WebhookCard, WebhookComment, WebhookDelivery, WebhookDeliveryError, WebhookDeliveryState,
    WebhookDeliveryType, WebhookEvent, WebhookFormSubmission, WebhookMember, WebhookPayload,
    WebhookTest,
};

#[cfg(test)]
mod tests {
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
        for member in ["url", "description", "events", "enabled"] {
            let body = format!("{{\"{member}\": null}}");
            assert!(
                serde_json::from_str::<WebhookEndpointPatch>(&body).is_err(),
                "{body}"
            );
        }
        let body = r#"{"url": "https://hooks.example/x", "events": ["card.created"]}"#;
        let new: NewWebhookEndpoint = serde_json::from_str(body).expect("an endpoint");
        assert_eq!(new.workspace_id, None);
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
}
