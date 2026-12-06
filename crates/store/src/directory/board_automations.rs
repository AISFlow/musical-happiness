//! Which boards the sweep of deadlines asks the rules of: read of every organization,
//! before the sweep enters each one's wall.

use super::IN_USE;
use crate::Store;
use crate::board_automations::due::DUE_REACHED;
use crate::error::StoreError;

impl Store {
    /// The boards, with their organizations, that have a rule of `dueReached` that runs,
    /// of workspaces and organizations in use (a board in the trash has no rules: they go
    /// with its row, as its forms do). Read by the partial index of such rules.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "the scheduled sweep of deadlines finds the boards of every organization"
    )]
    pub(crate) async fn boards_with_due_automations(
        &self,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql([
                    "SELECT DISTINCT a.org_id, a.container_id FROM board_automations AS a \
                     JOIN containers AS c ON c.id = a.container_id \
                     JOIN workspaces AS t ON t.id = c.workspace_id \
                     JOIN organizations AS o ON o.id = t.org_id \
                     WHERE a.enabled AND a.paused_reason IS NULL AND a.",
                    DUE_REACHED,
                ]);
                sql.push(IN_USE).push(" ORDER BY a.org_id, a.container_id");
                scope
                    .fetch_all(sql)
                    .await?
                    .iter()
                    .map(|row| Ok((row.id(0)?, row.id(1)?)))
                    .collect()
            })
            .await
    }
}
