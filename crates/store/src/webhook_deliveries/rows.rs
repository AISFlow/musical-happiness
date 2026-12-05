//! How the rows of `webhook_deliveries` are read: a claimed one, with its endpoint's
//! address and secret and the event to post, and one of an endpoint's log.

use fvoci_model::{
    OrgRole, WebhookCard, WebhookComment, WebhookDelivery, WebhookDeliveryError,
    WebhookDeliveryState, WebhookEvent, WebhookFormSubmission, WebhookMember, WebhookPayload,
    WebhookTest,
};

use super::ClaimedDelivery;
use crate::db::{FromRow, Row};
use crate::error::StoreError;

impl FromRow for ClaimedDelivery {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let id = |index: usize, column: &'static str| {
            row.opt_id(index)?.ok_or_else(|| StoreError::Corrupt {
                column,
                reason: "missing for its event type".to_owned(),
            })
        };
        let card = || -> Result<WebhookCard, StoreError> {
            Ok(WebhookCard {
                board_id: id(5, "board_id")?,
                card_id: id(6, "card_id")?,
            })
        };
        let event_type = row.text(3)?;
        let payload = match event_type.as_str() {
            "card.created" => WebhookPayload::CardCreated(card()?),
            "card.updated" => WebhookPayload::CardUpdated(card()?),
            "card.deleted" => WebhookPayload::CardDeleted(card()?),
            "comment.added" => WebhookPayload::CommentAdded(WebhookComment {
                board_id: id(5, "board_id")?,
                card_id: id(6, "card_id")?,
                comment_id: id(7, "comment_id")?,
            }),
            "form.submitted" => WebhookPayload::FormSubmitted(WebhookFormSubmission {
                board_id: id(5, "board_id")?,
                form_id: id(8, "form_id")?,
                card_id: id(6, "card_id")?,
            }),
            "member.joined" | "member.left" => {
                let member = WebhookMember {
                    user_id: id(9, "member_id")?,
                    role: row.opt_text(10)?.as_deref().map(org_role).transpose()?,
                };
                if event_type == "member.joined" {
                    WebhookPayload::MemberJoined(member)
                } else {
                    WebhookPayload::MemberLeft(member)
                }
            }
            "webhook.test" => WebhookPayload::WebhookTest(WebhookTest {}),
            other => {
                return Err(StoreError::Corrupt {
                    column: "event_type",
                    reason: format!("unknown event type {other:?}"),
                });
            }
        };
        let org_id = row.id(0)?;
        Ok(Self {
            endpoint_id: row.id(1)?,
            attempt: row.int(13)?,
            claim: row.int(14)?,
            url: row.text(15)?,
            secret_sealed: row.text(16)?,
            event: WebhookEvent {
                id: row.id(2)?,
                created_at: row.time(12)?,
                organization_id: org_id.clone(),
                workspace_id: row.opt_id(4)?,
                actor_id: row.opt_id(11)?,
                payload,
            },
            org_id,
        })
    }
}

fn org_role(text: &str) -> Result<OrgRole, StoreError> {
    match text {
        "admin" => Ok(OrgRole::Admin),
        "member" => Ok(OrgRole::Member),
        other => Err(StoreError::Corrupt {
            column: "member_role",
            reason: format!("unknown role {other:?}"),
        }),
    }
}

impl FromRow for WebhookDelivery {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let state = match row.text(3)?.as_str() {
            "pending" => WebhookDeliveryState::Pending,
            "delivered" => WebhookDeliveryState::Delivered,
            "failed" => WebhookDeliveryState::Failed,
            other => {
                return Err(StoreError::Corrupt {
                    column: "state",
                    reason: format!("unknown state {other:?}"),
                });
            }
        };
        let event_type = row.text(1)?;
        let event_type =
            serde_json::from_value(serde_json::Value::String(event_type)).map_err(|error| {
                StoreError::Corrupt {
                    column: "event_type",
                    reason: error.to_string(),
                }
            })?;
        let last_error = row
            .opt_text(9)?
            .map(|text| {
                serde_json::from_value(serde_json::Value::String(text)).map_err(|error| {
                    StoreError::Corrupt {
                        column: "last_error",
                        reason: error.to_string(),
                    }
                })
            })
            .transpose()?;
        Ok(Self {
            event_id: row.id(0)?,
            event_type,
            created_at: row.time(2)?,
            next_attempt_at: if state == WebhookDeliveryState::Pending {
                Some(row.time(5)?)
            } else {
                None
            },
            state,
            attempts: row.int(4)?,
            last_attempt_at: row.opt_time(6)?,
            last_status: row.opt_int(7)?,
            last_latency_ms: row.opt_int(8)?,
            last_error,
            delivered_at: row.opt_time(10)?,
        })
    }
}

/// The word of an error, as its column holds it.
pub(super) fn error_word(error: WebhookDeliveryError) -> &'static str {
    match error {
        WebhookDeliveryError::Timeout => "timeout",
        WebhookDeliveryError::Unreachable => "unreachable",
        WebhookDeliveryError::RefusedAddress => "refused_address",
        WebhookDeliveryError::Status => "status",
        WebhookDeliveryError::Redirect => "redirect",
        WebhookDeliveryError::SecretUnreadable => "secret_unreadable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_is_written_as_its_wire_word() {
        for error in [
            WebhookDeliveryError::Timeout,
            WebhookDeliveryError::Unreachable,
            WebhookDeliveryError::RefusedAddress,
            WebhookDeliveryError::Status,
            WebhookDeliveryError::Redirect,
            WebhookDeliveryError::SecretUnreadable,
        ] {
            assert_eq!(
                serde_json::to_value(error).expect("a word"),
                serde_json::json!(error_word(error))
            );
        }
    }
}
