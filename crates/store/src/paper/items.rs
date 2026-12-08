//! Visibility-filtered reads and deduplication lookups for `library_items` and backing
//! WebDAV files.

use fvoci_model::dav::DavNode;
use fvoci_model::dav::library_item::{LibraryItem, ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::paper::{IngestStatus, PaperScope, SkipReason};

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::db::{FromRow as _, Id, Row, Sql};
use crate::error::StoreError;

/// Joined row returned by [`Store::list_visible_library_items`] and [`Store::get_visible_library_item`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleLibraryItemRow {
    /// Underlying `library_items` record.
    pub item: LibraryItem,
    /// Backing WebDAV file name, if linked.
    pub file_name: Option<String>,
    /// Extraction job status (`none` if no job exists).
    pub ingest_status: IngestStatus,
    /// Optional skip reason.
    pub skip_reason: Option<SkipReason>,
    /// Number of indexed pages in `library_pages`.
    pub page_count: u32,
}

pub(crate) const VISIBLE_SELECT: &str = "SELECT li.org_id, li.owner_id, li.library_id, \
    li.item_key, li.visibility, li.workspace_id, li.title, li.authors, li.year::bigint, li.doi, \
    li.venue, li.citekey, li.dav_node_id, li.created_at, li.updated_at, n.name, j.status, \
    j.skip_reason, COALESCE(j.page_count, (SELECT count(*) FROM library_pages AS p \
    WHERE p.org_id = li.org_id AND p.dav_node_id = li.dav_node_id))::bigint \
    FROM library_items AS li \
    LEFT JOIN dav_nodes AS n ON n.org_id = li.org_id AND n.id = li.dav_node_id \
    LEFT JOIN library_ingest_jobs AS j ON j.org_id = li.org_id AND j.dav_node_id = li.dav_node_id ";

pub(crate) fn decode_visible_item_row(row: &Row) -> Result<VisibleLibraryItemRow, StoreError> {
    let item = LibraryItem::from_row(row)?;
    let file_name = row.opt_text(15)?;
    let ingest_status = row
        .opt_text(16)?
        .map(|s| {
            s.parse::<IngestStatus>().map_err(|_| StoreError::Corrupt {
                column: "status",
                reason: format!("unknown ingest status {s:?}"),
            })
        })
        .transpose()?
        .unwrap_or(IngestStatus::None);
    let skip_reason = row
        .opt_text(17)?
        .map(|s| {
            s.parse::<SkipReason>().map_err(|_| StoreError::Corrupt {
                column: "skip_reason",
                reason: format!("unknown skip reason {s:?}"),
            })
        })
        .transpose()?;
    let page_count = u32::try_from(row.int(18)?.max(0)).unwrap_or(u32::MAX);
    Ok(VisibleLibraryItemRow {
        item,
        file_name,
        ingest_status,
        skip_reason,
        page_count,
    })
}

fn push_scope_where(sql: &mut Sql, caller_id: &str, workspace_id: &str, scope_filter: PaperScope) {
    match scope_filter {
        PaperScope::All => {
            sql.push_bind("(li.owner_id = ", Id(caller_id))
                .push_bind(
                    " OR (li.visibility = 'workspace' AND li.workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
        }
        PaperScope::Mine => {
            sql.push_bind("li.owner_id = ", Id(caller_id));
        }
        PaperScope::Shared => {
            sql.push_bind(
                "li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            );
        }
    }
}

impl Store {
    /// Lists library items visible to `caller_id` within `workspace_id`, filtered by `scope_filter`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_visible_library_items(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<VisibleLibraryItemRow>, i64), StoreError> {
        self.with_conn(async |scope| {
            let mut count_sql =
                scope.sql("SELECT count(*)::bigint FROM library_items AS li WHERE ");
            push_scope_where(&mut count_sql, caller_id, workspace_id, scope_filter);
            let total: i64 = scope.first(count_sql).await?.unwrap_or(0);

            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE "]);
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(
                " ORDER BY li.updated_at DESC, li.library_id, li.item_key LIMIT ",
                limit.clamp(1, 200),
            )
            .push_bind(" OFFSET ", offset.max(0));
            let rows = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(decode_visible_item_row)
                .collect::<Result<Vec<_>, _>>()?;
            Ok((rows, total))
        })
        .await
    }

    /// Reads one library item by `(owner_id, library_id, item_key)` if visible to `caller_id`
    /// in `workspace_id`. Returns `Ok(None)` if missing or private to another user.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn get_visible_library_item(
        &self,
        caller_id: &str,
        workspace_id: &str,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<VisibleLibraryItemRow>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE li.owner_id = "]);
            sql.bind(Id(owner_id))
                .push_bind(" AND li.library_id = ", library_id.to_string())
                .push_bind(" AND li.item_key = ", item_key.as_str())
                .push_bind(" AND (li.owner_id = ", Id(caller_id))
                .push_bind(
                    " OR (li.visibility = 'workspace' AND li.workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
            scope
                .fetch_optional(sql)
                .await?
                .as_ref()
                .map(decode_visible_item_row)
                .transpose()
        })
        .await
    }

    /// Looks up a single visible library item by `item_key` alone (preferring caller-owned
    /// first, then shared with `workspace_id`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn find_visible_library_item_by_key(
        &self,
        caller_id: &str,
        workspace_id: &str,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<VisibleLibraryItemRow>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE li.item_key = "]);
            sql.bind(item_key.as_str())
                .push_bind(" AND (li.owner_id = ", Id(caller_id))
                .push_bind(
                    " OR (li.visibility = 'workspace' AND li.workspace_id = ",
                    Id(workspace_id),
                )
                .push_bind(")) ORDER BY (li.owner_id = ", Id(caller_id))
                .push(") DESC, li.updated_at DESC LIMIT 1");
            scope
                .fetch_optional(sql)
                .await?
                .as_ref()
                .map(decode_visible_item_row)
                .transpose()
        })
        .await
    }

    /// Finds an existing library item owned by `owner_id` with matching normalized DOI
    /// (case-insensitive) or citekey, for `.bib`/`.ris` and DOI/arXiv deduplication.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn find_owner_library_item_by_doi_or_citekey(
        &self,
        owner_id: &str,
        doi: Option<&str>,
        citekey: Option<&str>,
    ) -> Result<Option<LibraryItem>, StoreError> {
        if doi.is_none() && citekey.is_none() {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT org_id, owner_id, library_id, item_key, visibility, workspace_id, \
                 title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, \
                 updated_at FROM library_items WHERE owner_id = ",
            );
            sql.bind(Id(owner_id)).push(" AND (");
            match (doi, citekey) {
                (Some(d), Some(c)) => {
                    sql.push_bind("lower(doi) = lower(", d)
                        .push_bind(") OR citekey = ", c);
                }
                (Some(d), None) => {
                    sql.push_bind("lower(doi) = lower(", d).push(")");
                }
                (None, Some(c)) => {
                    sql.push_bind("citekey = ", c);
                }
                (None, None) => unreachable!(),
            }
            sql.push(") ORDER BY updated_at DESC LIMIT 1");
            scope.first(sql).await
        })
        .await
    }

    /// Returns a visible WebDAV resource node by `dav_node_id` if it belongs to `caller_id`'s
    /// personal root or `workspace_id`'s workspace root.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn get_visible_library_dav_node(
        &self,
        caller_id: &str,
        workspace_id: &str,
        dav_node_id: &str,
    ) -> Result<Option<DavNode>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
            sql.bind(Id(dav_node_id))
                .push(" AND kind = 'resource' AND NOT is_metadata_hidden AND (")
                .push_bind("(root_kind = 'personal' AND owner_id = ", Id(caller_id))
                .push_bind(
                    ") OR (root_kind = 'workspace' AND workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
            match scope.fetch_optional(sql).await {
                Ok(Some(row)) => DavNode::from_row(&row).map(Some),
                Ok(None) | Err(StoreError::InvalidId(_)) => Ok(None),
                Err(err) => Err(err),
            }
        })
        .await
    }
}
