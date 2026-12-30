//! The token an invitation's mail carries at an attempt: a member link opened and checked,
//! or a one-use guest link made for the recipient and kept across an uncertain delivery.

use fvoci_model::{Invitation, WorkspaceRole};
use fvoci_store::{ClaimedMail, MailedTo};
use serde::{Deserialize, Serialize};

use super::super::super::mail::{GuestLink, Mailer};
use super::super::{App, Inviting};
use super::InvitationMailFields;
use crate::auth::{now_millis, secret::token_digest};
use crate::error::AppError;

impl App {
    /// Resolves the invitation token for `mail` after metadata lookups: reuses a
    /// persisted guest child link if still live (else withdraws), mints a fresh guest
    /// child link with a sealed `retry_payload` otherwise, or opens a member link and
    /// verifies its digest and live permission before sending.
    pub(super) async fn resolve_invitation_token(
        &self,
        mail: &ClaimedMail,
        invitation: &Invitation,
        fields: &InvitationMailFields,
    ) -> Result<InvitationToken, AppError> {
        let (workspace_id, sender) = (&fields.workspace_id, &fields.sender);
        match (invitation.role, &fields.member_link, &fields.guest_link) {
            (WorkspaceRole::Guest, _, Some(saved)) => {
                let Ok(token) = self.inner.mail.open(&saved.token, &mail.id) else {
                    return Ok(InvitationToken::Unreadable);
                };
                let live = self
                    .store()
                    .live_invitation(&token_digest(&token), now_millis(), None)
                    .await?;
                let still_usable = live.is_some_and(|existing| {
                    existing.id == saved.id
                        && existing.workspace_id == *workspace_id
                        && existing.role == WorkspaceRole::Guest
                });
                if !still_usable {
                    return Ok(InvitationToken::Withdrawn);
                }
                match self
                    .invitation_for_mail(workspace_id, sender, &fields.digest)
                    .await
                {
                    Ok(_) => {}
                    Err(error) if error.is_refusal() => return Ok(InvitationToken::Withdrawn),
                    Err(error) => return Err(error),
                }
                Ok(InvitationToken::Ready(
                    token,
                    Some(GuestLink {
                        sender: sender.clone(),
                        workspace_id: workspace_id.clone(),
                        id: saved.id.clone(),
                        reused: true,
                        retry_payload: None,
                    }),
                ))
            }
            (WorkspaceRole::Guest, _, None) => {
                let link = match self
                    .guest_link_like(invitation, sender, &mail.recipient)
                    .await
                {
                    Ok(link) => link,
                    Err(error) if error.is_refusal() => return Ok(InvitationToken::Withdrawn),
                    Err(error) => return Err(error),
                };
                let token = link
                    .token
                    .ok_or_else(|| AppError::internal("a new link without its token"))?;
                let retry_payload = Mailer::payload(&InvitationMailFields {
                    workspace_id: fields.workspace_id.clone(),
                    sender: fields.sender.clone(),
                    digest: fields.digest.clone(),
                    member_link: fields.member_link.clone(),
                    guest_link: Some(SealedGuestLink {
                        id: link.id.clone(),
                        token: self.inner.mail.seal(&token, &mail.id),
                    }),
                    language: fields.language.clone(),
                })?;
                Ok(InvitationToken::Ready(
                    token,
                    Some(GuestLink {
                        sender: sender.clone(),
                        workspace_id: workspace_id.clone(),
                        id: link.id,
                        reused: false,
                        retry_payload: Some(retry_payload),
                    }),
                ))
            }
            (_, Some(sealed), _) => {
                let Ok(token) = self.inner.mail.open(sealed, &mail.id) else {
                    return Ok(InvitationToken::Unreadable);
                };
                if token_digest(&token) != fields.digest {
                    return Ok(InvitationToken::Unreadable);
                }
                match self
                    .invitation_for_mail(workspace_id, sender, &fields.digest)
                    .await
                {
                    Ok(_) => Ok(InvitationToken::Ready(token, None)),
                    Err(error) if error.is_refusal() => Ok(InvitationToken::Withdrawn),
                    Err(error) => Err(error),
                }
            }
            // A member's link queued as a guest's: its role changed meanwhile.
            (_, None, _) => Ok(InvitationToken::Withdrawn),
        }
    }

    /// A new one-use guest link like `invitation` (its board, its role on it and its
    /// end), made by `sender` for `recipient` of its mail, with its token, and recorded
    /// as `invitation`'s child mailed to `recipient`. The caller has asked whether
    /// `sender` may make such a link.
    async fn guest_link_like(
        &self,
        invitation: &Invitation,
        sender: &str,
        recipient: &str,
    ) -> Result<Invitation, AppError> {
        let (Some(container_id), Some(role)) = (
            invitation.container_id.as_deref(),
            invitation.container_role,
        ) else {
            return Err(AppError::internal(
                "a guest link without its board and role",
            ));
        };
        self.store_link(
            &invitation.workspace_id,
            sender,
            Inviting::Guest { container_id, role },
            Some(invitation.expires_at),
            Some(MailedTo {
                parent_id: &invitation.id,
                recipient,
            }),
        )
        .await
    }
}

/// Resolved invitation token for an outbox attempt.
pub(super) enum InvitationToken {
    Ready(String, Option<GuestLink>),
    Withdrawn,
    Unreadable,
}

/// A single-use guest child link persisted in an outbox payload across an uncertain
/// delivery timeout so a retry reuses the same link instead of minting another.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SealedGuestLink {
    id: String,
    token: String,
}
