//! The items of a workspace's reader: a clipped page kept, a page of the list, one item
//! with its snapshot and highlights, its marks and tags, and its deletion.

use std::time::Instant;

use fvoci_model::is_id;
use fvoci_model::reader::{
    Clipped, ItemChange, MAX_ITEMS, NewReaderItem, ReaderHighlight, ReaderItem, ReaderItemCursor,
    ReaderItemDetail, ReaderItemFilter, ReaderItemPage, ReaderSourceKind, ReaderView,
};

use super::search::push_every_word;
use super::{ITEM_COLUMNS, Origin, count_items, hold_reader, insert_item, too_many_items};
use crate::Store;
use crate::db::{FromRow, Id, Param, Scope, Sql, Time};
use crate::error::StoreError;

/// How long a list that searches the text of the items may take in the database.
const SEARCH_TIME: std::time::Duration = std::time::Duration::from_secs(5);

impl Store {
    /// The item of the workspace at `url`, if it keeps one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn reader_item_at(
        &self,
        workspace_id: &str,
        url: &str,
    ) -> Result<Option<ReaderItem>, StoreError> {
        if !is_id(workspace_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT ");
            sql.push(ITEM_COLUMNS)
                .push(" FROM reader_items AS ri WHERE ri.workspace_id = ")
                .bind(Id(workspace_id))
                .push_bind(" AND ri.org_id = ", org)
                .push_bind(" AND ri.url = ", url);
            scope.first::<ReaderItem>(sql).await
        })
        .await
    }

    /// Keeps a page clipped by `user_id`, unless the workspace keeps one of its address:
    /// that one is answered as it is (`created` false).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] past [`MAX_ITEMS`] items, and
    /// [`StoreError::NotFound`] if the workspace is gone.
    pub async fn save_reader_clip(
        &self,
        (workspace_id, user_id): (&str, &str),
        item: &NewReaderItem,
        now: i64,
    ) -> Result<Clipped, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let mut created = false;
            if count_items(scope, workspace_id, org.clone()).await? < MAX_ITEMS {
                let origin = Origin {
                    kind: ReaderSourceKind::Clip,
                    feed_id: None,
                    saved_by: Some(user_id),
                };
                created = insert_item(scope, (workspace_id, org.clone()), origin, item, now)
                    .await?
                    .is_some();
            }
            let mut sql =
                scope.sql("SELECT ri.id FROM reader_items AS ri WHERE ri.workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND ri.org_id = ", org)
                .push_bind(" AND ri.url = ", item.url.as_str());
            let Some(item_id) = scope.first::<String>(sql).await? else {
                return Err(too_many_items());
            };
            let item = item_detail(scope, workspace_id, &item_id, user_id).await?;
            Ok(Clipped { item, created })
        })
        .await
    }

    /// A page of the workspace's items as `filter` asks, the newest saved first. `None`
    /// if a search of their text did not end in its time (5 seconds).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails otherwise.
    pub async fn reader_items(
        &self,
        workspace_id: &str,
        filter: &ReaderItemFilter,
    ) -> Result<Option<ReaderItemPage>, StoreError> {
        if !is_id(workspace_id) {
            return Ok(Some(ReaderItemPage {
                items: Vec::new(),
                next_cursor: None,
            }));
        }
        let by = Instant::now() + SEARCH_TIME;
        self.with_conn(async |scope| {
            let limit = filter.limit.max(1);
            let sql = list_statement(scope, workspace_id, filter, limit)?;
            let rows = if filter.words.is_empty() {
                scope.fetch_all(sql).await?
            } else {
                let Some(rows) = scope.fetch_all_by(sql, by).await? else {
                    return Ok(None);
                };
                rows
            };
            let mut items = rows
                .iter()
                .map(ReaderItem::from_row)
                .collect::<Result<Vec<_>, _>>()?;
            let more = items.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            items.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more.then(|| items.last()).flatten().map(|last| {
                ReaderItemCursor {
                    created_at: last.created_at,
                    id: last.id.clone(),
                }
                .to_text()
            });
            Ok(Some(ReaderItemPage { items, next_cursor }))
        })
        .await
    }

    /// One item of the workspace with its snapshot and highlights, as `viewer` sees
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item.
    pub async fn reader_item(
        &self,
        workspace_id: &str,
        item_id: &str,
        viewer: &str,
    ) -> Result<ReaderItemDetail, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) || !is_id(viewer) {
            return Err(StoreError::not_found("reader item"));
        }
        self.read_snapshot(async |snapshot| {
            item_detail(snapshot.scope(), workspace_id, item_id, viewer).await
        })
        .await
    }

    /// Marks an item, or tags it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item.
    pub async fn patch_reader_item(
        &self,
        (workspace_id, item_id): (&str, &str),
        change: &ItemChange,
        now: i64,
    ) -> Result<ReaderItem, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) {
            return Err(StoreError::not_found("reader item"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("UPDATE reader_items SET updated_at = ");
            sql.changing_no_access().bind(Time(now));
            if let Some(read) = change.is_read {
                sql.push_bind(", is_read = ", read);
            }
            if let Some(starred) = change.is_starred {
                sql.push_bind(", is_starred = ", starred);
            }
            if let Some(archived) = change.is_archived {
                sql.push_bind(", is_archived = ", archived);
            }
            if let Some(tags) = change.tags.as_ref() {
                sql.push_bind(", tags_json = ", Param::jsonb(tags)?);
            }
            sql.push_bind(" WHERE id = ", Id(item_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org.clone());
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader item"));
            }
            item_row(scope, workspace_id, item_id, org).await
        })
        .await
    }

    /// Deletes an item, and its highlights with it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item.
    pub async fn delete_reader_item(
        &self,
        workspace_id: &str,
        item_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) {
            return Err(StoreError::not_found("reader item"));
        }
        self.with_write_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("DELETE FROM reader_items WHERE id = ");
            sql.changing_no_access()
                .bind(Id(item_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader item"));
            }
            Ok(())
        })
        .await
    }

    /// One item of the workspace, without its snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item.
    pub async fn reader_item_summary(
        &self,
        workspace_id: &str,
        item_id: &str,
    ) -> Result<ReaderItem, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) {
            return Err(StoreError::not_found("reader item"));
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            item_row(scope, workspace_id, item_id, org).await
        })
        .await
    }
}

/// The statement of a page of the list: one item more than `limit`, which says whether
/// a next page is there.
fn list_statement(
    scope: &Scope<'_>,
    workspace_id: &str,
    filter: &ReaderItemFilter,
    limit: u32,
) -> Result<Sql, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("SELECT ");
    sql.push(ITEM_COLUMNS)
        .push(" FROM reader_items AS ri WHERE ri.workspace_id = ")
        .bind(Id(workspace_id))
        .push_bind(" AND ri.org_id = ", org);
    let view = match filter.view {
        ReaderView::Inbox => Some(" AND NOT ri.is_archived"),
        ReaderView::Starred => Some(" AND ri.is_starred"),
        ReaderView::Archive => Some(" AND ri.is_archived"),
        ReaderView::All => None,
    };
    if let Some(view) = view {
        sql.push(view);
    }
    if let Some(feed_id) = filter.feed_id.as_deref() {
        sql.push_bind(" AND ri.feed_id = ", Id(feed_id));
    }
    if let Some(tag) = filter.tag.as_deref() {
        sql.push_bind(" AND ri.tags_json @> ", Param::jsonb(&[tag])?);
    }
    if filter.unread_only {
        sql.push(" AND NOT ri.is_read");
    }
    if let Some(cursor) = filter.cursor.as_ref() {
        sql.push_bind(" AND (ri.created_at, ri.id) < (", Time(cursor.created_at))
            .push_bind(", ", Id(&cursor.id))
            .push(")");
    }
    if !filter.words.is_empty() {
        sql.push(" AND ");
        push_every_word(&mut sql, &filter.words);
    }
    sql.push_bind(
        " ORDER BY ri.created_at DESC, ri.id DESC LIMIT ",
        i64::from(limit) + 1,
    );
    Ok(sql)
}

/// The item, without its snapshot.
async fn item_row(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    item_id: &str,
    org: Param,
) -> Result<ReaderItem, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(ITEM_COLUMNS)
        .push(" FROM reader_items AS ri WHERE ri.id = ")
        .bind(Id(item_id))
        .push_bind(" AND ri.workspace_id = ", Id(workspace_id))
        .push_bind(" AND ri.org_id = ", org);
    scope
        .first::<ReaderItem>(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("reader item"))
}

/// The item with its snapshot and its highlights, as `viewer` sees them.
pub(super) async fn item_detail(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    item_id: &str,
    viewer: &str,
) -> Result<ReaderItemDetail, StoreError> {
    let org = scope.org()?;
    let item = item_row(scope, workspace_id, item_id, org.clone()).await?;
    let mut sql = scope.sql("SELECT ri.content_markdown FROM reader_items AS ri WHERE ri.id = ");
    sql.bind(Id(item_id))
        .push_bind(" AND ri.org_id = ", org.clone());
    let content_markdown = scope.first::<String>(sql).await?.unwrap_or_default();
    let mut sql = scope.sql("SELECT ");
    super::highlights::push_highlight_columns(&mut sql, viewer);
    sql.push(" FROM reader_highlights AS rh WHERE rh.item_id = ")
        .bind(Id(item_id))
        .push_bind(" AND rh.workspace_id = ", Id(workspace_id))
        .push_bind(" AND rh.org_id = ", org)
        .push(" ORDER BY rh.start_offset, rh.id");
    let highlights: Vec<ReaderHighlight> = scope.all(sql).await?;
    Ok(ReaderItemDetail {
        item,
        content_markdown,
        highlights,
    })
}
