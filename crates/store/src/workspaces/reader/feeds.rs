//! The feeds of a workspace's reader: subscribing, the list, renaming and ending a
//! subscription. Their refresh is in `refresh`.

mod refresh;

use std::collections::HashSet;

use fvoci_model::reader::{
    FeedFetched, FeedState, MAX_FEEDS, MAX_ITEMS, NewReaderItem, ReaderCounts, ReaderFeed,
    ReaderFeedList, ReaderSourceKind, Subscribed,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::decode::{COUNT_COLUMNS, FEED_COLUMNS};
use super::{Origin, count_items, hold_reader, insert_item};
use crate::Store;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// The feeds of the workspace, by folder and title, and the counts of its items,
    /// read in one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn reader_feed_list(&self, workspace_id: &str) -> Result<ReaderFeedList, StoreError> {
        if !is_id(workspace_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT ");
            sql.push(FEED_COLUMNS)
                .push(" FROM reader_feeds AS rf WHERE rf.workspace_id = ")
                .bind(Id(workspace_id))
                .push_bind(" AND rf.org_id = ", org.clone())
                .push(" ORDER BY rf.folder, lower(rf.title), rf.id");
            let feeds: Vec<ReaderFeed> = scope.all(sql).await?;
            let mut sql = scope.sql("SELECT ");
            sql.push(COUNT_COLUMNS)
                .push(" FROM reader_items WHERE workspace_id = ")
                .bind(Id(workspace_id))
                .push_bind(" AND org_id = ", org);
            let counts = scope.first::<ReaderCounts>(sql).await?.unwrap_or_default();
            Ok(ReaderFeedList {
                feeds,
                counts,
                feed_limit: MAX_FEEDS,
                item_limit: MAX_ITEMS,
            })
        })
        .await
    }

    /// One feed of the workspace, with the validators of its last answer.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such feed.
    pub async fn reader_feed(
        &self,
        workspace_id: &str,
        feed_id: &str,
    ) -> Result<FeedState, StoreError> {
        if !is_id(workspace_id) || !is_id(feed_id) {
            return Err(StoreError::not_found("reader feed"));
        }
        self.with_conn(async |scope| feed_state(scope, workspace_id, feed_id).await)
            .await
    }

    /// The feed of the workspace at `feed_url`, if it subscribes to one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn reader_feed_at(
        &self,
        workspace_id: &str,
        feed_url: &str,
    ) -> Result<Option<ReaderFeed>, StoreError> {
        if !is_id(workspace_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            feed_at(scope, workspace_id, feed_url, org).await
        })
        .await
    }

    /// Subscribes the workspace to the feed at `feed_url`, read just now, and keeps its
    /// entries as items while the workspace has room. A feed the workspace subscribes
    /// to already is answered as it is (`created` false), its entries not kept again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] past [`MAX_FEEDS`] feeds, and
    /// [`StoreError::NotFound`] if the workspace is gone.
    pub async fn subscribe_reader_feed(
        &self,
        (workspace_id, user_id): (&str, &str),
        (feed_url, folder): (&str, &str),
        (fetched, entries): (&FeedFetched, &[NewReaderItem]),
        now: i64,
    ) -> Result<Subscribed, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            if let Some(feed) = feed_at(scope, workspace_id, feed_url, org.clone()).await? {
                return Ok(Subscribed {
                    feed,
                    created: false,
                    added: 0,
                });
            }
            let mut sql = scope.sql("SELECT COUNT(*) FROM reader_feeds WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", org.clone());
            let feeds = scope.first::<i64>(sql).await?.unwrap_or(0);
            if u64::try_from(feeds).unwrap_or(u64::MAX) >= MAX_FEEDS {
                let mut refused = Refusals::new();
                refused.refuse(
                    "feeds",
                    RefusalReason::TooLong,
                    format!("a workspace subscribes to at most {MAX_FEEDS} feeds"),
                );
                return Err(StoreError::Refused(refused));
            }
            let feed_id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO reader_feeds (id, org_id, workspace_id, created_by, title, \
                 feed_url, site_url, folder, etag, last_modified, last_fetched_at, \
                 refresh_claimed_at, created_at, updated_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&feed_id))
                .push_bind(", ", org.clone())
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", fetched.title.as_str())
                .push_bind(", ", feed_url)
                .push_bind(", ", fetched.site_url.as_str())
                .push_bind(", ", folder)
                .push_bind(", ", "")
                .push_bind(", ", "")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            let origin = Origin {
                kind: ReaderSourceKind::Rss,
                feed_id: Some(&feed_id),
                saved_by: Some(user_id),
            };
            let (added, full) =
                keep_entries(scope, (workspace_id, org), origin, entries, now).await?;
            if full {
                set_error(scope, workspace_id, &feed_id, "item_limit").await?;
            } else {
                set_fetched(scope, (workspace_id, &feed_id), Some((fetched, true)), now).await?;
            }
            let feed = feed_state(scope, workspace_id, &feed_id).await?.feed;
            Ok(Subscribed {
                feed,
                created: true,
                added,
            })
        })
        .await
    }

    /// Renames a feed or moves it to another folder.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such feed.
    pub async fn patch_reader_feed(
        &self,
        (workspace_id, feed_id): (&str, &str),
        (title, folder): (Option<&str>, Option<&str>),
        now: i64,
    ) -> Result<ReaderFeed, StoreError> {
        if !is_id(workspace_id) || !is_id(feed_id) {
            return Err(StoreError::not_found("reader feed"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("UPDATE reader_feeds SET updated_at = ");
            sql.changing_no_access().bind(Time(now));
            if let Some(title) = title {
                sql.push_bind(", title = ", title);
            }
            if let Some(folder) = folder {
                sql.push_bind(", folder = ", folder);
            }
            sql.push_bind(" WHERE id = ", Id(feed_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader feed"));
            }
            Ok(feed_state(scope, workspace_id, feed_id).await?.feed)
        })
        .await
    }

    /// Ends the workspace's subscription to a feed. Its entries stay, of no feed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such feed.
    pub async fn delete_reader_feed(
        &self,
        workspace_id: &str,
        feed_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(workspace_id) || !is_id(feed_id) {
            return Err(StoreError::not_found("reader feed"));
        }
        self.with_write_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("DELETE FROM reader_feeds WHERE id = ");
            sql.changing_no_access()
                .bind(Id(feed_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader feed"));
            }
            Ok(())
        })
        .await
    }
}

/// The feed of the workspace, with its validators.
async fn feed_state(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    feed_id: &str,
) -> Result<FeedState, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("SELECT ");
    sql.push(FEED_COLUMNS)
        .push(" FROM reader_feeds AS rf WHERE rf.id = ")
        .bind(Id(feed_id))
        .push_bind(" AND rf.workspace_id = ", Id(workspace_id))
        .push_bind(" AND rf.org_id = ", org);
    scope
        .first::<FeedState>(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("reader feed"))
}

/// The feed of the workspace at `feed_url`, if any.
async fn feed_at(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    feed_url: &str,
    org: Param,
) -> Result<Option<ReaderFeed>, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(FEED_COLUMNS)
        .push(" FROM reader_feeds AS rf WHERE rf.workspace_id = ")
        .bind(Id(workspace_id))
        .push_bind(" AND rf.org_id = ", org)
        .push_bind(" AND rf.feed_url = ", feed_url);
    scope.first::<ReaderFeed>(sql).await
}

/// Keeps the newest unseen `entries` while the workspace has room, storing the oldest of
/// that slice first so the newest receives the greatest `UUIDv7` identifier. Returns how
/// many were kept, and whether any new entries could not fit.
async fn keep_entries(
    scope: &mut Scope<'_>,
    (workspace_id, org): (&str, Param),
    origin: Origin<'_>,
    entries: &[NewReaderItem],
    now: i64,
) -> Result<(u32, bool), StoreError> {
    if entries.is_empty() {
        return Ok((0, false));
    }
    let mut seen = HashSet::with_capacity(entries.len());
    let unique: Vec<&NewReaderItem> = entries
        .iter()
        .filter(|entry| seen.insert(entry.url.as_str()))
        .collect();
    let mut sql = scope.sql("SELECT url FROM reader_items WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", org.clone())
        .push(" AND url IN (")
        .bind_list(unique.iter().map(|entry| entry.url.as_str()))
        .push(")");
    let existing: HashSet<String> = scope.all(sql).await?;
    let fresh: Vec<&NewReaderItem> = unique
        .into_iter()
        .filter(|entry| !existing.contains(entry.url.as_str()))
        .collect();
    if fresh.is_empty() {
        return Ok((0, false));
    }
    let kept = count_items(scope, workspace_id, org.clone()).await?;
    let room = usize::try_from(MAX_ITEMS.saturating_sub(kept)).unwrap_or(usize::MAX);
    let full = fresh.len() > room;
    let take = fresh.len().min(room);
    let mut added = 0_u32;
    for entry in fresh[..take].iter().rev() {
        let at = (workspace_id, org.clone());
        if insert_item(scope, at, origin, entry, now).await?.is_some() {
            added += 1;
        }
    }
    Ok((added, full))
}

/// Notes that the last refresh of the feed failed for `code`.
async fn set_error(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    feed_id: &str,
    code: &str,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("UPDATE reader_feeds SET last_error = ");
    sql.changing_no_access()
        .bind(code)
        .push_bind(" WHERE id = ", Id(feed_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND org_id = ", org);
    scope.execute(sql).await?;
    Ok(())
}

/// Notes that the feed was read at `now`, and what it said of itself if it changed.
async fn set_fetched(
    scope: &mut Scope<'_>,
    (workspace_id, feed_id): (&str, &str),
    fetched: Option<(&FeedFetched, bool)>,
    now: i64,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("UPDATE reader_feeds SET last_error = '', last_fetched_at = ");
    sql.changing_no_access().bind(Time(now));
    if let Some((fetched, keep_validators)) = fetched {
        if keep_validators {
            sql.push_bind(", etag = ", fetched.etag.as_str())
                .push_bind(", last_modified = ", fetched.last_modified.as_str());
        }
        sql.push_bind(", site_url = ", fetched.site_url.as_str())
            .push_bind(
                ", title = CASE WHEN title = '' THEN ",
                fetched.title.as_str(),
            )
            .push(" ELSE title END");
    }
    sql.push_bind(" WHERE id = ", Id(feed_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND org_id = ", org);
    scope.execute(sql).await?;
    Ok(())
}
