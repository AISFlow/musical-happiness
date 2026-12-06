//! Payload formatting presets for organization webhooks: native fvoci JSON, Slack Block
//! Kit, and Discord Embeds.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// How a webhook endpoint formats each delivered event's HTTP JSON body.
///
/// Every format carries only event identifiers and metadata — never card titles, bodies,
/// comment text, or member email addresses — and is signed identically with
/// `fvoci-signature` (HMAC-SHA256) and `fvoci-event-id`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WebhookPayloadFormat {
    /// Fvoci's native event JSON envelope (`id`, `type`, `organizationId`, `data`, ...).
    #[default]
    Fvoci,
    /// Slack Incoming Webhook payload with Block Kit blocks (`text`, `blocks`).
    Slack,
    /// Discord Webhook payload with rich embeds (`content`, `allowed_mentions`, `embeds`).
    Discord,
}

/// A word that is no [`WebhookPayloadFormat`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown webhook payload format {0:?}")]
pub struct ParseWebhookPayloadFormatError(pub String);

words!(
    WebhookPayloadFormat,
    ParseWebhookPayloadFormatError,
    Fvoci => "fvoci",
    Slack => "slack",
    Discord => "discord",
);
