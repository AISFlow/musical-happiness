//! The workspaces that go for good: those in the trash past a time, or past what the plan
//! of their organization keeps.

use crate::Store;
use crate::entitlements::TrashCutoff;
use crate::error::StoreError;

impl Store {
    /// The workspaces of every organization that were put in the trash before
    /// `deleted_before`, by organization and identifier: what the housekeeping removes
    /// for good, each in its organization ([`Store::purge_workspace`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn workspaces_to_purge(
        &self,
        deleted_before: i64,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.workspaces_to_purge_with(TrashCutoff::Before(deleted_before))
            .await
    }

    /// As [`Store::workspaces_to_purge`], applying `default_retention_millis` when plans
    /// are off or each organization's resolved `trash_retention_days` at `now` when on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn workspaces_to_purge_due(
        &self,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let cutoff = TrashCutoff::observe(self, now, default_retention_millis).await?;
        self.workspaces_to_purge_with(cutoff).await
    }
}
