//! What an import brings into a workspace's reader at once, nothing of it fetched: the
//! feeds of an OPML file, kept unread until their first refresh, and bookmarks, kept as
//! items clipped from no page yet; and the snapshot of such an item, read later.
//!
//! An import holds the workspace's row as every write of the reader that counts does
//! ([`hold_reader`]): the feeds and items it finds there, and the room it counts, stay so
//! until it commits. Rows go in by the hundred, one statement each.

use std::collections::HashSet;

use fvoci_model::reader::{
    CONTENT_MAX_CHARS, ImportKept, ImportedBookmark, ImportedFeed, MAX_FEEDS, MAX_ITEMS,
    NewReaderItem, ReaderItem, ReaderSourceKind,
};
use fvoci_model::{is_id, new_id};

use super::{ITEM_COLUMNS, count_items, hold_reader};
use crate::Store;
use crate::db::{Id, OptTime, Param, Scope, Time};
use crate::error::StoreError;

/// How many rows one statement of an import writes; past it, another statement.
const ROWS_A_STATEMENT: usize = 200;
/// How many addresses one statement looks for among those the workspace keeps.
const ADDRESSES_A_LOOKUP: usize = 1_000;
/// What stands between what an import noted of a page and the page, once read: a rule.
const SNAPSHOT_RULE: &str = "\n\n---\n\n";

impl Store {
    /// Subscribes the workspace to `feeds`, none of them read yet: each is due for its
    /// first refresh. A feed the workspace subscribes to already is counted as existing,
    /// and what passes [`MAX_FEEDS`] as over the limit.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace is gone.
    pub async fn import_reader_feeds(
        &self,
        (workspace_id, user_id): (&str, &str),
        feeds: &[ImportedFeed],
        now: i64,
    ) -> Result<ImportKept, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let mut sql = scope.sql("SELECT feed_url FROM reader_feeds WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", org.clone());
            let mut known: HashSet<String> = scope.all(sql).await?;
            let mut room = MAX_FEEDS.saturating_sub(count(known.len()));
            let mut kept = ImportKept::default();
            let mut fresh: Vec<&ImportedFeed> = Vec::new();
            for feed in feeds {
                if known.contains(&feed.feed_url) {
                    kept.existing += 1;
                } else if room == 0 {
                    kept.over_limit += 1;
                } else {
                    known.insert(feed.feed_url.clone());
                    room -= 1;
                    fresh.push(feed);
                }
            }
            for rows in fresh.chunks(ROWS_A_STATEMENT) {
                let added = insert_feeds(scope, (workspace_id, user_id, org.clone()), rows, now);
                let added = added.await?;
                kept.added += added;
                kept.existing += u32::try_from(rows.len()).unwrap_or(u32::MAX) - added;
            }
            Ok(kept)
        })
        .await
    }

    /// Keeps `bookmarks` as items of the workspace, saved by `user_id`, none of them
    /// fetched. A bookmark of an address the workspace keeps already is counted as
    /// existing and left as it is; what passes [`MAX_ITEMS`] is counted as over the limit.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace is gone.
    pub async fn import_reader_bookmarks(
        &self,
        (workspace_id, user_id): (&str, &str),
        bookmarks: &[ImportedBookmark],
        now: i64,
    ) -> Result<ImportKept, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let held = count_items(scope, workspace_id, org.clone()).await?;
            let mut room = MAX_ITEMS.saturating_sub(held);
            let mut known = HashSet::new();
            let addresses: Vec<&str> = bookmarks.iter().map(|b| b.item.url.as_str()).collect();
            for some in addresses.chunks(ADDRESSES_A_LOOKUP) {
                let mut sql = scope.sql("SELECT url FROM reader_items WHERE workspace_id = ");
                sql.bind(Id(workspace_id))
                    .push_bind(" AND org_id = ", org.clone())
                    .push(" AND url IN (")
                    .bind_list(some.iter().copied())
                    .push(")");
                known.extend(scope.all::<Vec<String>, String>(sql).await?);
            }
            let mut kept = ImportKept::default();
            let mut fresh: Vec<&ImportedBookmark> = Vec::new();
            for bookmark in bookmarks {
                if known.contains(&bookmark.item.url) {
                    kept.existing += 1;
                } else if room == 0 {
                    kept.over_limit += 1;
                } else {
                    known.insert(bookmark.item.url.clone());
                    room -= 1;
                    fresh.push(bookmark);
                }
            }
            for rows in fresh.chunks(ROWS_A_STATEMENT) {
                let at = (workspace_id, user_id, org.clone());
                let added = insert_bookmarks(scope, at, rows, now).await?;
                kept.added += added;
                kept.existing += u32::try_from(rows.len()).unwrap_or(u32::MAX) - added;
            }
            Ok(kept)
        })
        .await
    }

    /// Keeps the page read for an item an import brought, which no page was read for
    /// yet: its address as the page names it, its byline, and its text after what the
    /// import noted of it, which stays first, so that the passages marked in that note
    /// keep their places. An item whose page was read already is left as it is. Returns
    /// the item, as it is after.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item.
    pub async fn save_reader_snapshot(
        &self,
        workspace_id: &str,
        item_id: &str,
        page: &NewReaderItem,
        now: i64,
    ) -> Result<ReaderItem, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) {
            return Err(StoreError::not_found("reader item"));
        }
        let most = i64::try_from(CONTENT_MAX_CHARS).unwrap_or(i64::MAX);
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let mut sql = scope.sql("UPDATE reader_items SET canonical_url = ");
            sql.changing_no_access()
                .bind(page.canonical_url.as_str())
                .push_bind(
                    ", site_name = CASE WHEN site_name = '' THEN ",
                    page.site_name.as_str(),
                )
                .push_bind(
                    " ELSE site_name END, author = CASE WHEN author = '' THEN ",
                    page.author.as_str(),
                )
                .push_bind(
                    " ELSE author END, excerpt = CASE WHEN excerpt = '' THEN ",
                    page.excerpt.as_str(),
                )
                .push_bind(
                    " ELSE excerpt END, content_markdown = left(CASE WHEN content_markdown = '' \
                     THEN '' ELSE content_markdown || ",
                    SNAPSHOT_RULE,
                )
                .push_bind(" END || ", page.content_markdown.as_str())
                .push_bind(", CAST(", most)
                .push_bind(
                    " AS integer)), reading_minutes = ",
                    i64::from(page.reading_minutes),
                )
                .push_bind(
                    ", published_at = COALESCE(published_at, ",
                    OptTime(page.published_at),
                )
                .push_bind("), updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(item_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org.clone())
                .push_bind(" AND source_kind = ", ReaderSourceKind::Clip.as_str())
                .push(" AND canonical_url = ''");
            scope.execute(sql).await?;
            let mut sql = scope.sql("SELECT ");
            sql.push(ITEM_COLUMNS)
                .push_bind(" FROM reader_items AS ri WHERE ri.id = ", Id(item_id))
                .push_bind(" AND ri.workspace_id = ", Id(workspace_id))
                .push_bind(" AND ri.org_id = ", org);
            scope
                .first::<ReaderItem>(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("reader item"))
        })
        .await
    }
}

/// A number of rows as the bounds count them.
fn count(rows: usize) -> u64 {
    u64::try_from(rows).unwrap_or(u64::MAX)
}

/// Writes `rows`, feeds not read yet, in one statement. Returns how many went in.
async fn insert_feeds(
    scope: &mut Scope<'_>,
    (workspace_id, user_id, org): (&str, &str, Param),
    rows: &[&ImportedFeed],
    now: i64,
) -> Result<u32, StoreError> {
    let conflict = scope.tenant_conflict(&["workspace_id", "feed_url"]);
    let mut sql = scope.sql(
        "INSERT INTO reader_feeds (id, org_id, workspace_id, created_by, title, feed_url, \
         folder, created_at, updated_at) VALUES ",
    );
    sql.changing_no_access();
    for (index, feed) in rows.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(&new_id()))
            .push_bind(", ", org.clone())
            .push_bind(", ", Id(workspace_id))
            .push_bind(", ", Id(user_id))
            .push_bind(", ", feed.title.as_str())
            .push_bind(", ", feed.feed_url.as_str())
            .push_bind(", ", feed.folder.as_str())
            .push_bind(", ", Time(now))
            .push_bind(", ", Time(now))
            .push(")");
    }
    sql.push(" ON CONFLICT ")
        .push(&conflict)
        .push(" DO NOTHING");
    let added = scope.execute(sql).await?;
    Ok(u32::try_from(added).unwrap_or(u32::MAX))
}

/// Writes `rows`, bookmarks clipped from no page yet, in one statement. Returns how many
/// went in.
async fn insert_bookmarks(
    scope: &mut Scope<'_>,
    (workspace_id, user_id, org): (&str, &str, Param),
    rows: &[&ImportedBookmark],
    now: i64,
) -> Result<u32, StoreError> {
    let conflict = scope.tenant_conflict(&["workspace_id", "url"]);
    let mut sql = scope.sql(
        "INSERT INTO reader_items (id, org_id, workspace_id, saved_by, source_kind, url, \
         title, excerpt, content_markdown, is_read, is_starred, is_archived, tags_json, \
         created_at, updated_at) VALUES ",
    );
    sql.changing_no_access();
    for (index, bookmark) in rows.iter().enumerate() {
        let item = &bookmark.item;
        let saved_at = bookmark.saved_at.map_or(now, |at| at.min(now));
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(&new_id()))
            .push_bind(", ", org.clone())
            .push_bind(", ", Id(workspace_id))
            .push_bind(", ", Id(user_id))
            .push_bind(", ", ReaderSourceKind::Clip.as_str())
            .push_bind(", ", item.url.as_str())
            .push_bind(", ", item.title.as_str())
            .push_bind(", ", item.excerpt.as_str())
            .push_bind(", ", item.content_markdown.as_str())
            .push_bind(", ", bookmark.is_archived)
            .push_bind(", ", bookmark.is_starred)
            .push_bind(", ", bookmark.is_archived)
            .push_bind(", ", Param::jsonb(&item.tags)?)
            .push_bind(", ", Time(saved_at))
            .push_bind(", ", Time(now))
            .push(")");
    }
    sql.push(" ON CONFLICT ")
        .push(&conflict)
        .push(" DO NOTHING");
    let added = scope.execute(sql).await?;
    Ok(u32::try_from(added).unwrap_or(u32::MAX))
}
