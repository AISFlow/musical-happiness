//! Noting when a user is added to a non-template shared-organization container.

use fvoci_model::{NotificationKind, OrgKind};

use super::NOTED_AGAIN;
use crate::db::{Id, OptId, Scope, Time};
use crate::{Store, StoreError};

/// Who added whom to which shared-organization container, for [`Store::note_added_to_container`].
#[derive(Debug, Clone, Copy)]
pub struct AddedToContainerNotice<'a> {
    /// Target board, wiki, or course identifier.
    pub container_id: &'a str,
    /// User who received membership.
    pub recipient_id: &'a str,
    /// User who granted membership.
    pub actor_id: &'a str,
}

impl Store {
    /// Notes in `notification_outbox` that `notice.recipient_id` was added to a
    /// non-template shared-organization container `notice.container_id` by
    /// `notice.actor_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn note_added_to_container(
        &self,
        notice: AddedToContainerNotice<'_>,
    ) -> Result<(), StoreError> {
        let AddedToContainerNotice {
            container_id,
            recipient_id,
            actor_id,
        } = notice;
        if actor_id.is_empty()
            || actor_id == recipient_id
            || !fvoci_model::is_id(recipient_id)
            || !fvoci_model::is_id(container_id)
        {
            return Ok(());
        }
        self.with_write_conn(async |scope| {
            note_added_to_container_in_tx(scope, container_id, recipient_id, actor_id).await
        })
        .await
    }

    /// Notes in `notification_outbox` that every user in `recipient_ids` (excluding
    /// `actor_id` and invalid IDs) was added to a non-template shared-organization
    /// container `container_id` by `actor_id`, in a single SQL statement.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn note_added_to_container_batch(
        &self,
        container_id: &str,
        recipient_ids: &[String],
        actor_id: &str,
    ) -> Result<(), StoreError> {
        if actor_id.is_empty() || !fvoci_model::is_id(container_id) {
            return Ok(());
        }
        let recipients: Vec<&str> = recipient_ids
            .iter()
            .map(String::as_str)
            .filter(|id| *id != actor_id && fvoci_model::is_id(id))
            .collect();
        if recipients.is_empty() {
            return Ok(());
        }
        self.with_write_conn(async |scope| {
            note_added_to_container_batch_in_tx(scope, container_id, &recipients, actor_id).await
        })
        .await
    }
}

async fn note_added_to_container_in_tx(
    scope: &mut Scope<'_>,
    container_id: &str,
    recipient_id: &str,
    actor_id: &str,
) -> Result<(), StoreError> {
    if actor_id.is_empty() || actor_id == recipient_id {
        return Ok(());
    }
    note_added_to_container_batch_in_tx(scope, container_id, &[recipient_id], actor_id).await
}

async fn note_added_to_container_batch_in_tx(
    scope: &mut Scope<'_>,
    container_id: &str,
    recipient_ids: &[&str],
    actor_id: &str,
) -> Result<(), StoreError> {
    if actor_id.is_empty() || recipient_ids.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, \
         block_id, container_id, actor_id, seq, due_at) SELECT w.org_id, u.id, ",
    );
    sql.bind(NotificationKind::AddedToContainer.as_str())
        .push_bind(", ", Id(container_id))
        .push_bind(", ", Id(container_id))
        .push_bind(", bo.id, ", OptId(actor_id))
        .push_bind(", ", now)
        .push_bind(", ", Time(now))
        .push(" FROM containers AS bo JOIN workspaces AS w ON w.id = bo.workspace_id")
        .push(&scope.same_organization(&[("w", "bo")]))
        .push(" JOIN organizations AS o ON o.id = w.org_id")
        .push(" JOIN users AS u ON u.id IN (")
        .bind_list(recipient_ids.iter().copied().map(Id))
        .push_bind(") WHERE u.erased_at IS NULL AND bo.id = ", Id(container_id))
        .push_bind(" AND bo.is_template = ", false)
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push(NOTED_AGAIN);
    scope.execute(sql).await?;
    Ok(())
}
