//! The write of one library item: its row held first, then its key settled under the turn
//! of keys and the row written. Every write of items holds their rows before the turns
//! ([`crate::paper::citekeys::take_turns`]), as sharing and the plugin's sync do, so that
//! two writes of one item never wait for each other's turn (`40P01`).

use fvoci_model::dav::library_item::{LibraryItem, LibraryVisibility, UpsertLibraryItem};
use fvoci_model::paper::CitekeyOrigin;

use super::{LIBRARY_ITEM_COLUMNS, item_lock_key};
use crate::db::{FromRow as _, Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// Holds the row of `item` for the rest of the transaction, putting it down without a key
/// if it is new; [`write_library_item_row_in_tx`] then settles its key and writes it.
pub(crate) async fn hold_library_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<(), StoreError> {
    for _ in 0..3 {
        if put_library_item_row_in_tx(scope, item).await?
            || lock_library_item_row_in_tx(scope, item).await?.is_some()
        {
            return Ok(());
        }
    }
    Err(StoreError::NoRows)
}

/// Puts the row of `item` down without a key, held, if its key is no item's: whether it did.
pub(crate) async fn put_library_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<bool, StoreError> {
    let (vis_str, ws_id) = visibility_columns(&item.visibility);
    let now = scope.now_millis();
    let mut insert = scope.sql(
        "INSERT INTO library_items \
         (owner_id, library_id, item_key, visibility, workspace_id, title, authors, \
          year, doi, venue, dav_node_id, created_at, updated_at) VALUES (",
    );
    insert
        .bind(Id(&item.owner_id))
        .push_bind(", ", item.library_id.to_string())
        .push_bind(", ", item.item_key.as_str())
        .push_bind(", ", vis_str)
        .push_bind(", ", OptId(ws_id))
        .push_bind(", ", Param::OptText(item.title.clone()))
        .push_bind(", ", Param::opt_jsonb(item.authors.as_ref())?)
        .push_bind(", ", Param::OptInt(item.year.map(i64::from)))
        .push_bind(", ", Param::OptText(item.doi.clone()))
        .push_bind(", ", Param::OptText(item.venue.clone()))
        .push_bind(", ", OptId(item.dav_node_id.as_deref().unwrap_or_default()))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, owner_id, library_id, item_key) DO NOTHING \
             RETURNING item_key",
        );
    let inserted: Option<String> = scope
        .first(insert)
        .await
        .map_err(|e| e.missing_reference("library_item_target"))?;
    Ok(inserted.is_some())
}

/// Holds the row at the key of `item` for the rest of the transaction, and returns it as
/// it is, if there is one.
pub(crate) async fn lock_library_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<Option<LibraryItem>, StoreError> {
    let lock_key = item_lock_key(&item.owner_id, item.library_id, item.item_key.as_str());
    let mut lock = scope.sql([
        "SELECT ",
        LIBRARY_ITEM_COLUMNS,
        " FROM library_items WHERE owner_id = ",
    ]);
    lock.bind(Id(&item.owner_id))
        .push_bind(" AND library_id = ", item.library_id.to_string())
        .push_bind(" AND item_key = ", item.item_key.as_str())
        .push_lock(scope.row_lock(LockRank::LibraryItem, &lock_key, RowLock::Update));
    scope.first(lock).await
}

/// Holds the rows of `upserts`, in their order, then takes the turns of their keys
/// ([`crate::paper::citekeys::take_turns_of`]): what a write of several items does before
/// it writes each with [`write_library_item_row_in_tx`].
pub(crate) async fn hold_library_item_rows_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    upserts: &[UpsertLibraryItem],
) -> Result<(), StoreError> {
    for upsert in upserts {
        hold_library_item_row_in_tx(scope, upsert).await?;
    }
    crate::paper::citekeys::take_turns_of(scope, owner_id, upserts).await
}

/// Writes `item` over its row, held by [`hold_library_item_row_in_tx`], with the key
/// settled for it under the turn of keys. Its writer does not say where the key came
/// from: a key it leaves as it was keeps its origin, and one it changes is generated.
pub(crate) async fn write_library_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
    analyzed: &crate::paper::AnalyzedMetadata,
) -> Result<LibraryItem, StoreError> {
    write_row_in_tx(scope, item, analyzed, None).await
}

/// [`write_library_item_row_in_tx`] for an entry of a bibliography whose citekey came
/// from `origin`: the row's key is its source's only if the source gave it and it is
/// stored as given (a taken key is settled to another, which no source gave).
pub(crate) async fn write_bib_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
    analyzed: &crate::paper::AnalyzedMetadata,
    origin: CitekeyOrigin,
) -> Result<LibraryItem, StoreError> {
    write_row_in_tx(scope, item, analyzed, Some(origin)).await
}

async fn write_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
    analyzed: &crate::paper::AnalyzedMetadata,
    origin: Option<CitekeyOrigin>,
) -> Result<LibraryItem, StoreError> {
    let (vis_str, ws_id) = visibility_columns(&item.visibility);
    let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
    let citekey = crate::paper::citekeys::settle_in_tx(scope, item).await?;
    let given = item.citekey.as_deref().map(str::trim) == Some(citekey.as_str());
    let now = scope.now_millis();
    let mut sql = scope.sql("UPDATE library_items SET visibility = ");
    sql.bind(vis_str)
        .push_bind(", workspace_id = ", OptId(ws_id))
        .push_bind(", title = ", Param::OptText(item.title.clone()))
        .push_bind(", authors = ", authors_param)
        .push_bind(", year = ", Param::OptInt(item.year.map(i64::from)))
        .push_bind(", doi = ", Param::OptText(item.doi.clone()))
        .push_bind(", venue = ", Param::OptText(item.venue.clone()))
        .push_bind(", citekey = ", citekey.as_str());
    // `citekey` on the right of `SET` is the row's key before this write.
    match origin {
        Some(CitekeyOrigin::Source) if given => sql.push(", citekey_origin = 'source'"),
        Some(_) => sql.push(", citekey_origin = 'generated'"),
        None => sql
            .push_bind(", citekey_origin = CASE WHEN citekey = ", citekey.as_str())
            .push(" THEN citekey_origin ELSE 'generated' END"),
    };
    sql.push_bind(
        ", dav_node_id = ",
        OptId(item.dav_node_id.as_deref().unwrap_or_default()),
    )
    .push_bind(", updated_at = ", Time(now))
    .push_bind(" WHERE owner_id = ", Id(&item.owner_id))
    .push_bind(" AND library_id = ", item.library_id.to_string())
    .push_bind(" AND item_key = ", item.item_key.as_str())
    .push(" RETURNING ")
    .push(LIBRARY_ITEM_COLUMNS);
    let row = scope
        .fetch_optional(sql)
        .await
        .map_err(|e| e.missing_reference("library_item_target"))?
        .ok_or(StoreError::NoRows)?;
    let stored = LibraryItem::from_row(&row)?;
    let again = crate::paper::analyzed_again(item, stored.citekey.as_deref());
    crate::paper::upsert_item_search_in_tx(
        scope,
        &stored.owner_id,
        (stored.library_id, &stored.item_key),
        again.as_ref().unwrap_or(analyzed),
    )
    .await?;
    Ok(stored)
}

/// The `visibility` and `workspace_id` columns of `visibility`.
fn visibility_columns(visibility: &LibraryVisibility) -> (&'static str, &str) {
    match visibility {
        LibraryVisibility::Owner => ("owner", ""),
        LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
    }
}
