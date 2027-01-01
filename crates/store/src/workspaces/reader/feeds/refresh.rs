//! The refresh of a feed: its claim, the feeds whose refresh is due, and what a refresh
//! brought.

use fvoci_model::is_id;
use fvoci_model::reader::{FeedRead, FeedState, ReaderFeed, ReaderSourceKind};

use super::super::{Origin, hold_reader};
use super::{feed_state, keep_entries, set_error, set_fetched};
use crate::Store;
use crate::db::{Id, OptTime, Time};
use crate::error::StoreError;

impl Store {
    /// Takes the refresh of a feed: unless another began within `cooldown_ms` of `now`,
    /// notes that one begins now and answers the feed. `None` while one is cooling down.
    /// One statement, compare and set: two that ask at once do not both get it, and no
    /// transaction is held while the feed is fetched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such feed.
    pub async fn claim_reader_feed_refresh(
        &self,
        (workspace_id, feed_id): (&str, &str),
        cooldown_ms: i64,
        now: i64,
    ) -> Result<Option<FeedState>, StoreError> {
        if !is_id(workspace_id) || !is_id(feed_id) {
            return Err(StoreError::not_found("reader feed"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("UPDATE reader_feeds SET refresh_claimed_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE id = ", Id(feed_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org)
                .push_bind(
                    " AND (refresh_claimed_at IS NULL OR refresh_claimed_at <= ",
                    Time(now.saturating_sub(cooldown_ms)),
                )
                .push(")");
            let claimed = scope.execute(sql).await? > 0;
            let state = feed_state(scope, workspace_id, feed_id).await?;
            Ok(claimed.then_some(state))
        })
        .await
    }

    /// The feeds of the workspace whose refresh is due at `now` (none began within
    /// `cooldown_ms`), the longest due first, at most `limit` of them; and how many are
    /// due in all.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn due_reader_feeds(
        &self,
        workspace_id: &str,
        (cooldown_ms, now): (i64, i64),
        limit: i64,
    ) -> Result<(Vec<String>, u64), StoreError> {
        if !is_id(workspace_id) {
            return Ok((Vec::new(), 0));
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let due = OptTime(Some(now.saturating_sub(cooldown_ms)));
            let mut sql = scope.sql("SELECT id FROM reader_feeds WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(
                    " AND (refresh_claimed_at IS NULL OR refresh_claimed_at <= ",
                    due,
                )
                .push(") ORDER BY refresh_claimed_at NULLS FIRST, id")
                .push_bind(" LIMIT ", limit);
            let ids: Vec<String> = scope.all(sql).await?;
            let mut sql = scope.sql("SELECT COUNT(*) FROM reader_feeds WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", org)
                .push_bind(
                    " AND (refresh_claimed_at IS NULL OR refresh_claimed_at <= ",
                    due,
                )
                .push(")");
            let total = scope.first::<i64>(sql).await?.unwrap_or(0);
            Ok((ids, u64::try_from(total).unwrap_or(0)))
        })
        .await
    }

    /// Writes what a refresh of a feed brought: its validators and when it was read,
    /// or why it failed, and its new entries as items while the workspace has room.
    /// Returns the feed after it and how many entries were kept.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the feed went meanwhile.
    pub async fn finish_reader_feed_refresh(
        &self,
        (workspace_id, feed_id): (&str, &str),
        read: &FeedRead,
        now: i64,
    ) -> Result<(ReaderFeed, u32), StoreError> {
        if !is_id(workspace_id) || !is_id(feed_id) {
            return Err(StoreError::not_found("reader feed"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let state = feed_state(scope, workspace_id, feed_id).await?;
            let added = match read {
                FeedRead::Failed(code) => {
                    set_error(scope, workspace_id, feed_id, code).await?;
                    0
                }
                FeedRead::NotModified => {
                    set_fetched(scope, (workspace_id, feed_id), None, now).await?;
                    0
                }
                FeedRead::Fetched(fetched, entries) => {
                    let origin = Origin {
                        kind: ReaderSourceKind::Rss,
                        feed_id: Some(feed_id),
                        saved_by: state.feed.created_by.as_deref(),
                    };
                    let (added, full) =
                        keep_entries(scope, (workspace_id, org), origin, entries, now).await?;
                    // Do not advance validators when entries were skipped for item_limit.
                    set_fetched(scope, (workspace_id, feed_id), Some((fetched, !full)), now)
                        .await?;
                    if full {
                        set_error(scope, workspace_id, feed_id, "item_limit").await?;
                    }
                    added
                }
            };
            let feed = feed_state(scope, workspace_id, feed_id).await?.feed;
            Ok((feed, added))
        })
        .await
    }
}
