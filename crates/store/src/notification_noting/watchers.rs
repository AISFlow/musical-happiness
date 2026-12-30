//! The watchers of a block: who is made one, where they are not already.

use fvoci_model::{ContainerKinds, OrgKind};

use super::BATCH;
use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// Makes `users` watchers of `block_id`, where they are not already: on a board or a
/// wiki that is no template, of an organization people work in together, for users
/// that are accounts, as [`Noted::push_noted`] narrows what is noted.
pub(super) async fn watch(
    scope: &mut Scope<'_>,
    block_id: &str,
    users: &[&str],
) -> Result<(), StoreError> {
    watch_all(scope, &[block_id], users).await
}

/// Makes `users` watchers of each of `block_ids`, as [`watch`] makes them of one.
pub(super) async fn watch_all(
    scope: &mut Scope<'_>,
    block_ids: &[&str],
    users: &[&str],
) -> Result<(), StoreError> {
    let users: Vec<&str> = users
        .iter()
        .copied()
        .filter(|user| fvoci_model::is_id(user))
        .collect();
    let now = scope.now_millis();
    for blocks in block_ids.chunks(BATCH) {
        for batch in users.chunks(BATCH) {
            let mut sql = scope.sql(
                "INSERT INTO subscriptions (org_id, block_type, block_id, \
                 user_id, notified_at, created_at) SELECT b.org_id, b.type, b.id, u.id, ",
            );
            sql.bind(Time(now))
                .push_bind(", ", Time(now))
                .push(" FROM blocks AS b JOIN containers AS bo ON bo.id = b.container_id")
                .push(&scope.same_organization(&[("bo", "b")]))
                .push(" JOIN workspaces AS w ON w.id = bo.workspace_id")
                .push(&scope.same_organization(&[("w", "bo")]))
                .push(" JOIN organizations AS o ON o.id = w.org_id")
                .push(" JOIN users AS u ON u.id IN (")
                .bind_list(batch.iter().map(|user| Id(user)))
                .push(") WHERE u.erased_at IS NULL AND b.id IN (")
                .bind_list(blocks.iter().map(|block_id| Id(block_id)))
                .push_bind(") AND bo.is_template = ", false);
            crate::container_kinds::push_kinds(&mut sql, "bo.kind", ContainerKinds::NOTIFIED);
            sql.push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
                // In one order, whoever watches: two writers of the same rows wait for
                // one another's, and never each for the other's.
                .push(" ORDER BY b.id, u.id ON CONFLICT (block_id, user_id) DO NOTHING");
            scope.execute(sql).await?;
        }
    }
    Ok(())
}

impl Store {
    /// Makes a user who was given a card a watcher of it, where they are not already:
    /// for the server that tells them of it, once it found that they read the card.
    /// Nothing is made of a card of a template, of one's own space, for an erased user
    /// or of a card that is gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn watch_given(&self, block_id: &str, user_id: &str) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| watch(scope, block_id, &[user_id]).await)
            .await
    }
}
