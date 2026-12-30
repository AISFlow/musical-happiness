//! The notice of a change of address, mailed to the address the account had before.

use fvoci_model::{MailKind, new_id};
use fvoci_store::{ClaimedMail, MailDraft, MailPayload};
use serde::{Deserialize, Serialize};

use super::super::App;
use super::super::mail::{Content, Letter, Mailer, SecretLink, SecretPage, Written};
use crate::error::AppError;

impl App {
    /// The notice of a change of an account's address, carrying `revert`, the secret of
    /// the link that gives the address back, sealed for the message: `None` where no
    /// mail is sent.
    pub(super) fn notice(&self, revert: Option<&str>) -> Result<Option<Notice>, AppError> {
        if !self.config().mail_enabled() {
            return Ok(None);
        }
        let id = new_id();
        let payload = Mailer::payload(&NoticeMail {
            revert: revert.map(|revert| self.inner.mail.seal(revert, &id)),
        })?;
        Ok(Some(Notice { id, payload }))
    }

    /// Writes the notice `mail` of a changed address, with the link back, or of an
    /// address given back, in the account's language. The change it tells of happened,
    /// and stays so: an account waiting to be deleted still receives it, and it is
    /// withdrawn only once the account is gone or out of use.
    pub(in crate::app) async fn write_email_notice(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<NoticeMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Withdrawn);
        };
        let Some(username) = self.account_username_of(user_id).await? else {
            return Ok(Written::Withdrawn);
        };
        let language = self.mail_language(user_id, None).await;
        let content = match (mail.kind, fields.revert) {
            (MailKind::EmailChanged, Some(sealed)) => {
                let Ok(revert) = self.inner.mail.open(&sealed, &mail.id) else {
                    return Ok(Written::Unreadable);
                };
                let link = SecretLink::new(
                    self.settings().server_url(),
                    SecretPage::RevertEmail,
                    &revert,
                );
                Content::email_changed(&link, &username, language)
            }
            (MailKind::EmailReverted, None) => Content::email_reverted(&username, language),
            _ => return Ok(Written::Unreadable),
        };
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content,
            },
            None,
        ))
    }
}

/// The payload of a notice of an address: the secret of the link back, sealed, for
/// the notice of a change; none for that of an address given back.
#[derive(Debug, Serialize, Deserialize)]
struct NoticeMail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revert: Option<String>,
}

/// A notice of an address, to be queued with what it tells of.
pub(super) struct Notice {
    id: String,
    payload: MailPayload,
}

impl Notice {
    pub(super) fn draft(&self) -> MailDraft<'_> {
        MailDraft {
            id: &self.id,
            payload: &self.payload,
        }
    }
}
