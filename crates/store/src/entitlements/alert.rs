//! The notice to an organization's administrators that its forms took the month's cap of
//! its plan: to each, a notification of the card that took it and, where the server
//! sends mail and they have an address of their own, a message ([`MailKind::FormQuota`],
//! which no cap holds back), once a month, in the transaction of that card.

use fvoci_model::{MailKind, NotificationKind, OrgRole, PeriodYm, new_id};
use serde_json::json;

use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::mail_outbox::{self, MailPayload, NewMail};
use crate::notification_outbox::keep_newest;

/// The card that took the cap of the month, and where it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FormAlert<'a> {
    /// The organization.
    pub(crate) org_id: &'a str,
    /// The workspace of the board.
    pub(crate) workspace_id: &'a str,
    /// The board the form is on.
    pub(crate) board_id: &'a str,
    /// The card.
    pub(crate) card_id: &'a str,
    /// When the form took it.
    pub(crate) at: i64,
    /// The most notifications a person has.
    pub(crate) most_notifications: i64,
    /// Whether the server sends mail: a message is queued only then.
    pub(crate) mail: bool,
}

/// Who was told of the cap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FormAlerted {
    /// The administrators notified, by identifier.
    pub(crate) told: Vec<String>,
    /// Whether a message was queued to any of them.
    pub(crate) mailed: bool,
}

/// Tells each administrator of `alert.org_id` in use (not deleted, and whose processing
/// is not suspended under PIPA Art. 37) that its forms took the cap of the month of
/// `alert.at`: a notification about the card, which they see only while they read it,
/// and a message to the address of their own, if they have one (an account a provider
/// made has none) and the server sends mail.
pub(crate) async fn alert_form_admins(
    scope: &mut Scope<'_>,
    alert: &FormAlert<'_>,
) -> Result<FormAlerted, StoreError> {
    let period = PeriodYm::of_millis(alert.at).map_err(|_| StoreError::TimeOutOfRange(alert.at))?;
    let mut sql = scope.sql(
        "SELECT u.id, u.email, COALESCE(s.language, '') FROM organization_members AS m \
         JOIN users AS u ON u.id = m.user_id \
         LEFT JOIN user_settings AS s ON s.user_id = u.id WHERE m.org_id = ",
    );
    sql.bind(Id(alert.org_id))
        .push_bind(" AND m.role = ", OrgRole::Admin.as_str())
        .push(" AND u.deleted_at IS NULL AND u.processing_suspended_at IS NULL ORDER BY u.id");
    let admins = scope.fetch_all(sql).await?;
    let mut alerted = FormAlerted::default();
    for admin in admins {
        let (user_id, email, language) = (admin.id(0)?, admin.text(1)?, admin.text(2)?);
        notify(scope, alert, &user_id).await?;
        alerted.told.push(user_id.clone());
        if !alert.mail || email.is_empty() {
            continue;
        }
        let payload = MailPayload::new(
            json!({
                "workspaceId": alert.workspace_id,
                "boardId": alert.board_id,
                "period": period.to_string(),
                "resetsAt": period.resets_at_millis(),
                "language": language,
            })
            .to_string(),
        );
        let id = new_id();
        let mail = NewMail {
            id: &id,
            kind: MailKind::FormQuota,
            recipient: &email,
            user_id: Some(&user_id),
            org_id: Some(alert.org_id),
            payload: &payload,
            now: alert.at,
        };
        mail_outbox::insert_mail(scope, &mail).await?;
        alerted.mailed = true;
    }
    Ok(alerted)
}

impl Store {
    /// Whether `user_id` administers the handle's organization, is in use (their
    /// processing not suspended) and has the address `email` still: whom a notice of its
    /// forms' cap goes to as it is written.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn administers_at(&self, user_id: &str, email: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT 1 FROM organization_members AS m JOIN users AS u ON u.id = m.user_id \
                 WHERE m.org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND m.user_id = ", Id(user_id))
                .push_bind(" AND m.role = ", OrgRole::Admin.as_str())
                .push_bind(" AND u.email = ", email)
                .push(" AND u.deleted_at IS NULL AND u.processing_suspended_at IS NULL");
            scope.exists(sql).await
        })
        .await
    }
}

async fn notify(
    scope: &mut Scope<'_>,
    alert: &FormAlert<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, block_id, \
         container_id, created_at, updated_at) VALUES (",
    );
    sql.bind(Id(user_id))
        .push_bind(", ", Id(&new_id()))
        .push_bind(", ", Id(alert.org_id))
        .push_bind(", ", NotificationKind::FormQuotaReached.as_str())
        .push_bind(", ", Id(alert.card_id))
        .push_bind(", ", Id(alert.card_id))
        .push_bind(", ", Id(alert.board_id))
        .push_bind(", ", Time(alert.at))
        .push_bind(", ", Time(alert.at))
        .push(")");
    scope.execute(sql).await?;
    keep_newest(scope, user_id, alert.most_notifications).await
}
