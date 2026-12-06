//! Sending an existing invitation under the same permissions as making its link.
//!
//! A request queues one message a recipient in the outbox, in one transaction of its
//! own: the request is the cause, and writes nothing else. A member link is mailed as
//! it is, its secret sealed in the message's payload; a guest's link is made for the
//! recipient by the sender at each attempt, and revoked unless the way took it.

use fvoci_model::{Invitation, InvitationMail, MailKind, MailOutcome, WorkspaceRole, new_id};
use fvoci_store::{ClaimedMail, MailPayload, MailedTo, NewMail};
use serde::{Deserialize, Serialize};

use super::super::language::Language;
use super::super::mail::{
    Content, GuestLink, InvitationRefusal, Invited, Letter, Mailer, Place, Reservation, Written,
};
use super::{App, Inviting, name_shown};
use crate::auth::{now_millis, secret::token_digest};
use crate::error::{AppError, Reason};

impl App {
    /// Queues individual messages carrying this workspace's existing invitation.
    ///
    /// # Errors
    /// Returns 404 without mail or a usable link in this workspace, 403 when the
    /// sender cannot invite, 400 if any recipient is not a single email address or
    /// there are more than `invitation_mail_recipients`, and 429 when the workspace's or
    /// the organization's hourly limit would be passed. Any refusal queues none of the
    /// messages.
    pub async fn email_invitation(
        &self,
        workspace_id: &str,
        sender: &str,
        mut request: InvitationMail,
    ) -> Result<(), AppError> {
        if !self.config().mail_enabled() {
            return Err(AppError::not_found("route"));
        }
        let recipients = self.parse_invitation_recipients(&request.recipients)?;
        let invitation = self
            .invitation_for_mail(workspace_id, sender, &token_digest(&request.token))
            .await?;
        let limit = self.config().smtp.invitation_mail_recipients;
        // Distinct recipients are no more than those named, which fit in the limit.
        let count = u32::try_from(recipients.len()).unwrap_or(limit);
        // The handle is the organization's the workspace is in: what it holds of the
        // mail is counted under it, at its own limit.
        let Some(org) = self.store().tenant().org_id() else {
            return Err(AppError::internal(
                "invitation mail outside an organization",
            ));
        };
        let group_quota = self
            .inner
            .mail
            .count_invitations(
                workspace_id,
                &org,
                self.limits().invitation_mail_per_hour,
                count,
            )
            .map_err(|refused| match refused {
                InvitationRefusal::WorkspaceHourlyLimit(wait) => AppError::quota_reached(
                    "the workspace sent its hourly invitation mail; try again later",
                    Reason::InvitationMailLimit,
                    wait,
                ),
                InvitationRefusal::OrgHourlyLimit(wait) => AppError::quota_reached(
                    "the organization sent its hourly invitation mail; try again later",
                    Reason::InvitationMailLimit,
                    wait,
                ),
            })?;
        request.recipients = recipients;
        let admitted = self
            .inner
            .mail
            .admit_invitation_addresses(&request.recipients);
        let refund_quotas = || {
            self.inner
                .mail
                .give_back_invitation_addresses(&request.recipients, &admitted);
            self.inner
                .mail
                .give_back_invitations(workspace_id, &org, group_quota);
        };
        let messages = match self.invitation_messages(&invitation, sender, &request, &admitted) {
            Ok(messages) => messages,
            Err(error) => {
                refund_quotas();
                return Err(error);
            }
        };
        let now = now_millis();
        let mails: Vec<NewMail<'_>> = messages
            .iter()
            .map(|(id, recipient, payload)| NewMail {
                id,
                kind: MailKind::Invitation,
                recipient,
                user_id: None,
                org_id: Some(&org),
                payload,
                now,
            })
            .collect();
        let held_list = match self.store().queue_mail(&mails).await {
            Ok(held_list) => held_list,
            Err(error) => {
                refund_quotas();
                return Err(error.into());
            }
        };
        for held in held_list {
            let outcome = MailOutcome::OverQuota.as_str();
            self.metrics().mail_outcome(held.as_str(), outcome);
        }
        // Only spawn pace-parity pass turns for throttled recipients once queuing commits.
        for allowed in &admitted {
            if allowed.is_none() {
                self.spawn_background(self.inner.mail.pass(MailKind::Invitation));
            }
        }
        if !mails.is_empty() {
            self.wake_mail();
        }
        Ok(())
    }

    /// Validates, normalizes, and deduplicates the named invitation recipients.
    fn parse_invitation_recipients(&self, raw: &[String]) -> Result<Vec<String>, AppError> {
        let limit = self.config().smtp.invitation_mail_recipients;
        if !u32::try_from(raw.len()).is_ok_and(|named| named <= limit) {
            return Err(AppError::bad_request(format!(
                "at most {limit} recipients may be named at once"
            ))
            .with_field("recipients")
            .with_reason(Reason::TooManyRecipients)
            .with_limit(u64::from(limit)));
        }
        let mut recipients = std::collections::BTreeSet::new();
        for recipient in raw {
            let normalized = recipient.trim().to_owned();
            if recipient.contains(['\r', '\n'])
                || !fvoci_model::is_email_valid(&normalized)
                || normalized.parse::<lettre::Address>().is_err()
            {
                return Err(AppError::bad_request(
                    "every recipient must be a single email address",
                )
                .with_field("recipients"));
            }
            recipients.insert(with_lowercase_domain(&normalized));
        }
        if recipients.is_empty() {
            return Err(AppError::bad_request("at least one recipient is required")
                .with_field("recipients"));
        }
        Ok(recipients.into_iter().collect())
    }

    /// The messages of `request` of `invitation` by `sender`, one per admitted recipient
    /// (`Some(_)` in `admitted`): (its identifier, its recipient, its payload).
    fn invitation_messages(
        &self,
        invitation: &Invitation,
        sender: &str,
        request: &InvitationMail,
        admitted: &[Option<Reservation>],
    ) -> Result<Vec<(String, String, MailPayload)>, AppError> {
        let mut messages = Vec::new();
        for (recipient, allowed) in request.recipients.iter().zip(admitted) {
            if allowed.is_none() {
                continue;
            }
            let id = new_id();
            let payload = Mailer::payload(&InvitationMailFields {
                workspace_id: invitation.workspace_id.clone(),
                sender: sender.to_owned(),
                digest: token_digest(&request.token),
                // A guest's link is made for each recipient as their message leaves.
                member_link: (invitation.role != WorkspaceRole::Guest)
                    .then(|| self.inner.mail.seal(&request.token, &id)),
                guest_link: None,
                language: request.language.clone(),
            })?;
            messages.push((id, recipient.clone(), payload));
        }
        Ok(messages)
    }

    /// The invitation of the link under `digest` in this workspace, which `sender` may
    /// mail: the same checks before it is queued and before each attempt.
    async fn invitation_for_mail(
        &self,
        workspace_id: &str,
        sender: &str,
        digest: &str,
    ) -> Result<Invitation, AppError> {
        // A member link is mailed as it is, so it must let somebody in still; a guest
        // link is only what each recipient's own link is made like, and goes out after
        // it was used too (while it is neither revoked nor ended).
        let invitation = self
            .store()
            .unended_invitation(digest, now_millis())
            .await?
            .filter(|invitation| invitation.workspace_id == workspace_id)
            .filter(|invitation| {
                invitation.role == WorkspaceRole::Guest
                    || invitation
                        .max_uses
                        .is_none_or(|most| invitation.uses < most)
            })
            .ok_or_else(|| AppError::not_found("invitation"))?;
        if self
            .inviter_who_may_still_invite(&invitation)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("invitation"));
        }
        let mut by_sender = invitation.clone();
        sender.clone_into(&mut by_sender.created_by);
        if self
            .inviter_who_may_still_invite(&by_sender)
            .await?
            .is_none()
        {
            return Err(AppError::forbidden(
                "only who may make this invitation may email it",
            ));
        }
        Ok(invitation)
    }

    /// Writes the invitation message `mail` as its attempt comes: withdrawn once its
    /// link is revoked or ended or its sender may no longer send it. A guest's link is
    /// made for the recipient now by the sender, or reused if a prior attempt timed out
    /// with uncertain delivery.
    pub(in crate::app) async fn write_invitation(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<InvitationMailFields>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let (workspace_id, sender) = (&fields.workspace_id, &fields.sender);
        let invitation = match self
            .invitation_for_mail(workspace_id, sender, &fields.digest)
            .await
        {
            Ok(invitation) => invitation,
            Err(error) if error.is_refusal() => return Ok(Written::Withdrawn),
            Err(error) => return Err(error),
        };
        // Read before anything is made for this recipient: nothing that is left behind
        // by a failure here needs revoking.
        let names = match self.names_of_invitation(&invitation, sender).await {
            Ok(names) => names,
            Err(error) if error.is_refusal() => return Ok(Written::Withdrawn),
            Err(error) => return Err(error),
        };
        let language = self
            .invitation_language(&mail.recipient, sender, &fields)
            .await?;
        let (token, guest) = match self
            .resolve_invitation_token(mail, &invitation, &fields)
            .await?
        {
            InvitationToken::Ready(token, guest) => (token, guest),
            InvitationToken::Withdrawn => return Ok(Written::Withdrawn),
            InvitationToken::Unreadable => return Ok(Written::Unreadable),
        };
        let link = self.settings().server_url().at(&format!("/invite/{token}"));
        let content = Content::invitation(&link, language, invitation.role, &names.invited())
            .with_invitation_notice(
                &names.organization,
                invitation.role,
                self.inner.mail.kept_days(),
                &self.privacy_links().contact(),
            );
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content,
            },
            guest.map(Box::new),
        ))
    }

    /// Resolves the invitation token for `mail` after metadata lookups: reuses a
    /// persisted guest child link if still live (else withdraws), mints a fresh guest
    /// child link with a sealed `retry_payload` otherwise, or opens a member link and
    /// verifies its digest and live permission before sending.
    async fn resolve_invitation_token(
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

    /// The language of an invitation to `recipient` mailed by `sender`: the recipient's
    /// own if they have an account and the mail is written in it, else the sender's,
    /// else the request's, else English.
    async fn invitation_language(
        &self,
        recipient: &str,
        sender: &str,
        fields: &InvitationMailFields,
    ) -> Result<Language, AppError> {
        let recipient_language = match self.store().get_user_by_email(recipient).await {
            Ok(user) => Language::written_in(self.user_settings(&user.id).await?.language.as_str()),
            Err(error) if error.is_not_found() => None,
            Err(error) => return Err(AppError::from(error)),
        };
        let sender_language =
            Language::written_in(self.user_settings(sender).await?.language.as_str());
        Ok(Language::first_of([
            recipient_language,
            sender_language,
            Language::written_in(&fields.language),
        ]))
    }

    /// The names a message of `invitation` says, as the page the recipient's link opens
    /// does (`App::preview_invitation`): who made the link they get, the workspace it
    /// leads into (the organization, to them) and, for a guest, the board or wiki; and
    /// the name of the organization, which its notice of PIPA Article 20 says entered
    /// the address. A member link is the one link that was made, by whoever made it; a
    /// guest link is made for the recipient by `sender` as the message leaves.
    ///
    /// # Errors
    /// Returns 404 for a board or wiki that is gone, the 404 a link to it would answer,
    /// and for an organization that is gone; otherwise the store's error.
    async fn names_of_invitation(
        &self,
        invitation: &Invitation,
        sender: &str,
    ) -> Result<InvitationNames, AppError> {
        let inviter = self.user(link_maker(invitation, sender)).await?;
        let workspace = self.workspace(&invitation.workspace_id).await?;
        let place = match invitation.container_id.as_deref() {
            Some(container_id) => {
                let container = self.store().get_container(container_id).await?;
                Some((container.kind, container.title))
            }
            None => None,
        };
        let organization = self.organization().await?;
        Ok(InvitationNames {
            inviter: name_shown(inviter),
            workspace: workspace.title,
            organization: organization.name,
            place,
        })
    }

    /// Revokes the guest link `id` made by `sender` for a recipient its message did not
    /// reach; a failure is logged.
    pub(in crate::app) async fn revoke_undelivered_guest_link(
        &self,
        workspace_id: &str,
        sender: &str,
        id: &str,
    ) {
        match self
            .store()
            .revoke_invitation(workspace_id, id, Some(sender), now_millis())
            .await
        {
            Ok(true) => tracing::info!(
                invitation_id = %id,
                workspace_id,
                "a link nobody received was revoked"
            ),
            Ok(false) => {}
            Err(error) => tracing::warn!(
                %error,
                invitation_id = %id,
                "a link nobody received could not be revoked"
            ),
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

/// Who made the link a recipient of `invitation` gets, mailed by `sender`: a guest's
/// link is made for them by the sender as the message leaves, a member's is the one
/// link, as it was made.
fn link_maker<'a>(invitation: &'a Invitation, sender: &'a str) -> &'a str {
    match invitation.role {
        WorkspaceRole::Guest => sender,
        WorkspaceRole::Admin | WorkspaceRole::Member => &invitation.created_by,
    }
}

/// Resolved invitation token for an outbox attempt.
enum InvitationToken {
    Ready(String, Option<GuestLink>),
    Withdrawn,
    Unreadable,
}

/// A single-use guest child link persisted in an outbox payload across an uncertain
/// delivery timeout so a retry reuses the same link instead of minting another.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedGuestLink {
    id: String,
    token: String,
}

/// The payload of an invitation message: what it is checked and written by again at
/// each attempt.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvitationMailFields {
    workspace_id: String,
    sender: String,
    /// The digest of the link that was mailed (a member's) or that each recipient's own
    /// is made like (a guest's).
    digest: String,
    /// A member's link, sealed for the message: the store keeps its digest only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member_link: Option<String>,
    /// A guest child link minted on an earlier uncertain attempt, sealed for `mail.id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guest_link: Option<SealedGuestLink>,
    /// The language the request asked for.
    language: String,
}

/// What a message of an invitation names, read once for the message and owned.
struct InvitationNames {
    inviter: String,
    /// The workspace the link leads into, which the message calls the organization to
    /// its reader, as the page of the link does.
    workspace: String,
    /// The name of the organization whose person entered the address, which the notice
    /// of PIPA Article 20 names: what the account made through the link is told its
    /// data came from (`organizations.name`).
    organization: String,
    place: Option<(fvoci_model::ContainerKind, String)>,
}

impl InvitationNames {
    fn invited(&self) -> Invited<'_> {
        Invited {
            inviter: &self.inviter,
            organization: &self.workspace,
            place: self
                .place
                .as_ref()
                .map(|(kind, title)| Place { kind: *kind, title }),
        }
    }
}

/// The address with its domain in lower case, which names the same mailbox; the local
/// part keeps its case, which a mail server may tell apart.
fn with_lowercase_domain(address: &str) -> String {
    match address.rsplit_once('@') {
        Some((local, domain)) => format!("{local}@{}", domain.to_lowercase()),
        None => address.to_owned(),
    }
}
