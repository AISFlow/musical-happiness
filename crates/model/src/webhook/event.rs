//! What is posted to an endpoint, and its log: the events and their payloads, which
//! name what changed by identifiers alone, and how a delivery stands.

use serde::{Deserialize, Serialize};

use crate::OrgRole;

/// How a delivery stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookDeliveryState {
    /// Still to be posted: at `nextAttemptAt`.
    Pending,
    /// The endpoint answered 2xx.
    Delivered,
    /// Every attempt failed; it is tried again only when an administrator asks.
    Failed,
}

/// What a delivery of the log is of: an event of a type an endpoint hears of
/// (`WebhookEventType`), or a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub enum WebhookDeliveryType {
    /// `card.created`.
    #[serde(rename = "card.created")]
    CardCreated,
    /// `card.updated`.
    #[serde(rename = "card.updated")]
    CardUpdated,
    /// `card.deleted`.
    #[serde(rename = "card.deleted")]
    CardDeleted,
    /// `comment.added`.
    #[serde(rename = "comment.added")]
    CommentAdded,
    /// `form.submitted`.
    #[serde(rename = "form.submitted")]
    FormSubmitted,
    /// `member.joined`.
    #[serde(rename = "member.joined")]
    MemberJoined,
    /// `member.left`.
    #[serde(rename = "member.left")]
    MemberLeft,
    /// A test an administrator asked for.
    #[serde(rename = "webhook.test")]
    Test,
}

/// Why an attempt failed, in the server's words: never the receiver's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookDeliveryError {
    /// The endpoint did not answer in time.
    Timeout,
    /// The endpoint could not be reached: no connection, or no TLS.
    Unreachable,
    /// The endpoint's host is, or resolves to, an address the server does not post to.
    RefusedAddress,
    /// The endpoint answered with a status other than 2xx (`lastStatus`).
    Status,
    /// The endpoint answered with a redirect, which is not followed.
    Redirect,
    /// The endpoint's secret does not open with the server's key: rotate it.
    SecretUnreadable,
}

/// One event's delivery to an endpoint, as its log lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    /// The event's identifier (`fvoci-event-id`).
    pub event_id: String,
    /// What happened; `webhook.test` for a test.
    #[serde(rename = "type")]
    pub event_type: WebhookDeliveryType,
    /// When it happened, in milliseconds since the epoch.
    pub created_at: i64,
    /// How it stands.
    pub state: WebhookDeliveryState,
    /// How many times it was posted.
    pub attempts: i64,
    /// When it is posted next, while it is pending; none while its endpoint is off.
    pub next_attempt_at: Option<i64>,
    /// When it was posted last.
    pub last_attempt_at: Option<i64>,
    /// The status the endpoint answered last; `null` where it gave none.
    pub last_status: Option<i64>,
    /// How long the last attempt took, in milliseconds.
    pub last_latency_ms: Option<i64>,
    /// Why the last attempt failed, if it did.
    pub last_error: Option<WebhookDeliveryError>,
    /// When the endpoint took it.
    pub delivered_at: Option<i64>,
}

/// What an event is about, by its type: the `type` and `data` members of a
/// [`WebhookEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", content = "data")]
pub enum WebhookPayload {
    /// A card was made, or came back from the trash.
    #[serde(rename = "card.created")]
    CardCreated(WebhookCard),
    /// A card was changed (not moved in the order of a view alone). Several changes of it
    /// before the first was posted are one.
    #[serde(rename = "card.updated")]
    CardUpdated(WebhookCard),
    /// A card went to the trash.
    #[serde(rename = "card.deleted")]
    CardDeleted(WebhookCard),
    /// A comment was added to a card.
    #[serde(rename = "comment.added")]
    CommentAdded(WebhookComment),
    /// A public form made a card.
    #[serde(rename = "form.submitted")]
    FormSubmitted(WebhookFormSubmission),
    /// Somebody became a member.
    #[serde(rename = "member.joined")]
    MemberJoined(WebhookMember),
    /// A member left, or was removed.
    #[serde(rename = "member.left")]
    MemberLeft(WebhookMember),
    /// An administrator asked for a test: nothing happened.
    #[serde(rename = "webhook.test")]
    WebhookTest(WebhookTest),
}

/// A card an event is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookCard {
    /// The board it is on.
    pub board_id: String,
    /// The card.
    pub card_id: String,
}

/// A comment an event is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookComment {
    /// The board of the card.
    pub board_id: String,
    /// The card it is on.
    pub card_id: String,
    /// The comment.
    pub comment_id: String,
}

/// A form's submission an event is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookFormSubmission {
    /// The board of the form.
    pub board_id: String,
    /// The form.
    pub form_id: String,
    /// The card it made.
    pub card_id: String,
}

/// A member an event is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookMember {
    /// The member's identifier.
    pub user_id: String,
    /// What they are in the organization: given for `member.joined`, `null` for
    /// `member.left`.
    pub role: Option<OrgRole>,
}

/// The data of a test: nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WebhookTest {}

/// What is posted to an endpoint: the body of every delivery, signed
/// (`fvoci-signature`) and named (`fvoci-event-id`, the same as `id`) in its headers.
/// The same event is posted with the same body every time it is tried, but that
/// `actorId` turns `null` once its account is erased; a receiver that has an event's
/// `id` already has it, whatever the bytes of the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEvent {
    /// The event's identifier.
    pub id: String,
    /// When it happened, in milliseconds since the epoch.
    pub created_at: i64,
    /// The organization it happened in.
    pub organization_id: String,
    /// The workspace it happened in; `null` for an event of the organization's members
    /// and for a test.
    pub workspace_id: Option<String>,
    /// Who did it, where they are a member of the organization; `null` for a guest, a
    /// form's sender, the server, or an account that is gone: an account erased before
    /// its event is delivered is forgotten from it, and the attempts after are posted
    /// with `null` where those before carried the identifier.
    pub actor_id: Option<String>,
    /// What happened, and to what.
    #[serde(flatten)]
    pub payload: WebhookPayload,
}
