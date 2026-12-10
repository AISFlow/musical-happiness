//! The reader of a workspace: its feeds (`reader_feeds`), what it keeps
//! (`reader_items`) and the passages marked in it (`reader_highlights`).
//!
//! Every statement names the workspace and the handle's organization besides the wall
//! (`org_wall`); the caller has entered the workspace as a member who is no guest. A
//! write that counts against a bound (the feeds of a workspace, its items, the
//! highlights of an item) holds the workspace's row first (`FOR NO KEY UPDATE`), so
//! that two of them do not both see room for one. No statement here fetches anything:
//! what a page or a feed said is read by the server before its transaction begins.

mod cards;
mod decode;
mod feeds;
mod highlights;
mod imports;
mod items;
mod search;

use fvoci_model::reader::{MAX_ITEMS, NewReaderItem, ReaderSourceKind};
use fvoci_model::{RefusalReason, Refusals, new_id};

use crate::db::{Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// The columns of an item `ri`, without its snapshot, as [`decode`] reads them.
const ITEM_COLUMNS: &str = "\
    ri.id, ri.workspace_id, ri.feed_id, ri.saved_by, ri.source_kind, ri.url, \
    ri.canonical_url, ri.title, ri.site_name, ri.author, ri.excerpt, \
    CAST(ri.reading_minutes AS BIGINT), ri.published_at, ri.is_read, ri.is_starred, \
    ri.is_archived, ri.tags_json, \
    (SELECT COUNT(*) FROM reader_highlights AS rh \
     WHERE rh.org_id = ri.org_id AND rh.item_id = ri.id), \
    ri.created_at, ri.updated_at";

/// Holds the workspace's row against the other writes of its reader that count, until
/// the transaction ends, and finds the workspace and its organization live. Returns the
/// handle's organization.
async fn hold_reader(scope: &mut Scope<'_>, workspace_id: &str) -> Result<Param, StoreError> {
    let org = scope.org()?;
    let lock = scope.row_lock(
        LockRank::Workspace,
        workspace_id,
        RowLock::NoKeyUpdate.of("w"),
    );
    let mut sql = scope.sql(
        "SELECT w.id FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id \
         WHERE w.id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_lock(lock);
    if scope.fetch_optional(sql).await?.is_none() {
        return Err(StoreError::not_found("workspace"));
    }
    Ok(org)
}

/// How many items the workspace keeps.
async fn count_items(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    org: Param,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*) FROM reader_items WHERE workspace_id = ");
    sql.bind(Id(workspace_id)).push_bind(" AND org_id = ", org);
    let count = scope.first::<i64>(sql).await?.unwrap_or(0);
    Ok(u64::try_from(count).unwrap_or(0))
}

/// The refusal of an item past [`MAX_ITEMS`].
fn too_many_items() -> StoreError {
    let mut refused = Refusals::new();
    refused.refuse(
        "items",
        RefusalReason::TooLong,
        format!("a workspace keeps at most {MAX_ITEMS} reader items"),
    );
    StoreError::Refused(refused)
}

/// Where a new item comes from.
#[derive(Debug, Clone, Copy)]
struct Origin<'a> {
    kind: ReaderSourceKind,
    feed_id: Option<&'a str>,
    saved_by: Option<&'a str>,
}

/// Stores `item` unless the workspace keeps one of its address. Returns the new item's
/// identifier, `None` where one of the address is there.
async fn insert_item(
    scope: &mut Scope<'_>,
    (workspace_id, org): (&str, Param),
    origin: Origin<'_>,
    item: &NewReaderItem,
    now: i64,
) -> Result<Option<String>, StoreError> {
    let id = new_id();
    let reading_minutes = i64::from(item.reading_minutes);
    let conflict = scope.tenant_conflict(&["workspace_id", "url"]);
    let mut sql = scope.sql(
        "INSERT INTO reader_items (id, org_id, workspace_id, feed_id, saved_by, source_kind, \
         url, canonical_url, title, site_name, author, excerpt, content_markdown, \
         reading_minutes, published_at, tags_json, created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&id))
        .push_bind(", ", org)
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", OptId(origin.feed_id.unwrap_or("")))
        .push_bind(", ", OptId(origin.saved_by.unwrap_or("")))
        .push_bind(", ", origin.kind.as_str())
        .push_bind(", ", item.url.as_str())
        .push_bind(", ", item.canonical_url.as_str())
        .push_bind(", ", item.title.as_str())
        .push_bind(", ", item.site_name.as_str())
        .push_bind(", ", item.author.as_str())
        .push_bind(", ", item.excerpt.as_str())
        .push_bind(", ", item.content_markdown.as_str())
        .push_bind(", ", reading_minutes)
        .push_bind(", ", OptTime(item.published_at))
        .push_bind(", ", Param::jsonb(&item.tags)?)
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT ")
        .push(&conflict)
        .push(" DO NOTHING RETURNING id");
    let inserted = scope.fetch_optional(sql).await?;
    Ok(inserted.map(|_| id))
}
