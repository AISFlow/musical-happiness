//! Organization-scoped personal API token reads ([`Store::api_tokens_of_organization`]).

use fvoci_model::{ApiToken, MemberApiToken};

use super::{LISTED_COLUMNS, attach_workspaces};
use crate::Store;
use crate::db::{FromRow, Time};
use crate::error::StoreError;

impl Store {
    /// The tokens that reach a workspace of the handle's organization and open anything
    /// at `now`, the newest first, each with those of its workspaces that are of this
    /// organization and its non-erased owner's identity: what its administrators see of
    /// their members' tokens, which is none of what the token opens elsewhere or where it
    /// was used from.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for a handle of none, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn api_tokens_of_organization(
        &self,
        now: i64,
    ) -> Result<Vec<MemberApiToken>, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql([
                "SELECT ",
                LISTED_COLUMNS,
                ", u.username, u.display_name FROM api_tokens AS t \
                 LEFT JOIN users AS u ON u.id = t.user_id AND u.erased_at IS NULL \
                 WHERE EXISTS (SELECT 1 FROM api_token_workspaces AS tw WHERE tw.token_id = t.id",
            ]);
            sql.push_bind(" AND tw.org_id = ", org.clone())
                .push(") AND t.revoked_at IS NULL")
                .push_bind(" AND t.expires_at > ", Time(now))
                .push(" ORDER BY t.created_at DESC, t.id");
            let rows = scope.fetch_all(sql).await?;
            let mut tokens = Vec::with_capacity(rows.len());
            let mut owners = Vec::with_capacity(rows.len());
            for row in &rows {
                tokens.push(ApiToken::from_row(row)?);
                owners.push((row.opt_text(11)?, row.opt_text(12)?));
            }
            let mut sql = scope.sql(
                "SELECT tw.token_id, tw.workspace_id, tw.org_id, w.name \
                 FROM api_token_workspaces AS tw JOIN workspaces AS w ON w.id = tw.workspace_id",
            );
            sql.push(&scope.same_organization(&[("tw", "w")]))
                .push_bind(" WHERE tw.org_id = ", org)
                .push(" AND w.deleted_at IS NULL ORDER BY w.name, w.id");
            attach_workspaces(&mut tokens, &scope.fetch_all(sql).await?)?;
            Ok(tokens
                .into_iter()
                .zip(owners)
                .map(|(token, (username, display_name))| {
                    MemberApiToken::from_with_owner(token, username, display_name)
                })
                .collect())
        })
        .await
    }
}
