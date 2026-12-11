//! Visibility-filtered reads and deduplication lookups for `library_items` and backing
//! WebDAV files.

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::DavNode;
use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::passages::PieceKind;
use fvoci_model::paper::{
    IngestStatus, PaperScope, PaperVisibilityKind, ParsedBibEntry, SkipReason,
};

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::db::{FromRow as _, Id, Row, Sql};
use crate::error::StoreError;
use crate::library_items::{
    bib_matches_in_tx, hold_library_item_rows_in_tx, lock_existing_bib_matches_in_tx,
    plan_bib_upserts, write_bib_item_row_in_tx,
};

pub(super) fn parse_opt_authors(
    row: &Row,
    idx: usize,
    col: &'static str,
) -> Result<Option<Vec<fvoci_model::dav::library_item::LibraryAuthor>>, StoreError> {
    let val = row.json(idx, col)?;
    if val.is_null() {
        return Ok(None);
    }
    serde_json::from_value(val)
        .map(Some)
        .map_err(|e| StoreError::Corrupt {
            column: col,
            reason: e.to_string(),
        })
}

pub(super) fn decode_backlink_row(
    row: &Row,
) -> Result<fvoci_model::paper::PaperBacklinkView, StoreError> {
    Ok(fvoci_model::paper::PaperBacklinkView {
        citation_id: row.id(0)?,
        workspace_id: row.id(1)?,
        container_id: row.id(2)?,
        container_title: row.text(3)?,
        block_id: row.id(4)?,
        block_title: row.text(5)?,
        target_kind: super::citations::parse_target_kind(row, 6)?,
        page_number: row.opt_int(7)?.and_then(|p| u32::try_from(p).ok()),
        quote: row.opt_text(8)?,
        created_at: row.time(9)?,
        inline: false,
    })
}

/// Atomic result of [`Store::batch_import_bibliography_items`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchImportBibliographyResult {
    /// Count of newly created items.
    pub imported: u32,
    /// Count of existing items updated via DOI/citekey deduplication.
    pub updated: u32,
    /// Count of skipped empty entries.
    pub skipped: u32,
    /// Count of private entries left out as they match an item shared in a workspace.
    pub left_shared: u32,
    /// Up to 50 created/updated items ready for HTTP response rendering.
    pub items: Vec<VisibleLibraryItemRow>,
}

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
    /// What those pieces are, once the file was read.
    pub piece_kind: Option<PieceKind>,
}

pub(crate) const VISIBLE_SELECT: &str = "SELECT li.org_id, li.owner_id, li.library_id, \
    li.item_key, li.visibility, li.workspace_id, li.title, li.authors, li.year::bigint, li.doi, \
    li.venue, li.citekey, n.id, li.created_at, li.updated_at, n.name, j.status, \
    j.skip_reason, COALESCE(j.page_count, (SELECT count(*) FROM library_pages AS p \
    WHERE p.org_id = li.org_id AND p.dav_node_id = n.id))::bigint, j.piece_kind \
    FROM library_items AS li \
    LEFT JOIN dav_nodes AS n ON n.org_id = li.org_id AND n.id = li.dav_node_id \
    AND n.deleted_at IS NULL \
    LEFT JOIN library_ingest_jobs AS j ON j.org_id = li.org_id AND j.dav_node_id = n.id ";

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
        piece_kind: super::jobs::decode_piece_kind(row.opt_text(19)?)?,
    })
}

pub(crate) fn push_item_visible_sql(sql: &mut Sql, caller_id: &str, workspace_id: &str) {
    sql.push_bind("((li.owner_id = ", Id(caller_id))
        .push_bind(
            " AND (li.visibility = 'owner' OR li.workspace_id = ",
            Id(workspace_id),
        )
        .push_bind(
            ")) OR (li.visibility = 'workspace' AND li.workspace_id = ",
            Id(workspace_id),
        )
        .push("))");
}

fn push_scope_where(sql: &mut Sql, caller_id: &str, workspace_id: &str, scope_filter: PaperScope) {
    match scope_filter {
        PaperScope::All => push_item_visible_sql(sql, caller_id, workspace_id),
        PaperScope::Mine => {
            sql.push_bind("(li.owner_id = ", Id(caller_id))
                .push_bind(
                    " AND (li.visibility = 'owner' OR li.workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
        }
        PaperScope::Shared => {
            sql.push_bind(
                "(li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            )
            .push(")");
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
                .push_bind(" AND ((li.owner_id = ", Id(caller_id))
                .push_bind(
                    " AND (li.visibility = 'owner' OR li.workspace_id = ",
                    Id(workspace_id),
                )
                .push_bind(
                    ")) OR (li.visibility = 'workspace' AND li.workspace_id = ",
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

    /// Looks up a single visible library item by `item_key` (and optional `library_id`),
    /// preferring caller-owned items first, then items shared with `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn find_visible_library_item_by_key(
        &self,
        caller_id: &str,
        workspace_id: &str,
        library_id: Option<ZoteroLibraryId>,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<VisibleLibraryItemRow>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE li.item_key = "]);
            sql.bind(item_key.as_str());
            if let Some(lib_id) = library_id {
                sql.push_bind(" AND li.library_id = ", lib_id.to_string());
            }
            sql.push_bind(" AND ((li.owner_id = ", Id(caller_id))
                .push_bind(
                    " AND (li.visibility = 'owner' OR li.workspace_id = ",
                    Id(workspace_id),
                )
                .push_bind(
                    ")) OR (li.visibility = 'workspace' AND li.workspace_id = ",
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

    /// Finds an existing library item owned by `owner_id` with `item_key` across any
    /// Zotero `library_id` (preferring `users/1`, then most recently updated).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn find_owner_library_item_by_key(
        &self,
        owner_id: &str,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<LibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT org_id, owner_id, library_id, item_key, visibility, workspace_id, \
                 title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, \
                 updated_at FROM library_items WHERE owner_id = ",
            );
            sql.bind(Id(owner_id))
                .push_bind(" AND item_key = ", item_key.as_str())
                .push(" ORDER BY (library_id = 'users/1') DESC, updated_at DESC LIMIT 1");
            scope.first(sql).await
        })
        .await
    }

    /// Finds an item of `owner_id` by its normalized DOI (case-insensitive) or by the citekey
    /// its source gave it (`citekey_origin = 'source'`): a key fvoci generated names no work.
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
                        .push(") OR (doi IS NULL AND citekey_origin = 'source'")
                        .push_bind(" AND citekey = ", c)
                        .push(")");
                }
                (Some(d), None) => {
                    sql.push_bind("lower(doi) = lower(", d).push(")");
                }
                (None, Some(c)) => {
                    sql.push_bind("citekey_origin = 'source' AND citekey = ", c);
                }
                (None, None) => unreachable!(),
            }
            sql.push(") ORDER BY (doi IS NOT NULL) DESC, updated_at DESC LIMIT 1");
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
            let mut sql = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE deleted_at IS NULL AND id = ",
            ]);
            sql.bind(Id(dav_node_id))
                .push(" AND kind = 'resource' AND NOT is_metadata_hidden AND (")
                .push_bind("(root_kind = 'personal' AND owner_id = ", Id(caller_id))
                .push_bind(
                    ") OR (root_kind = 'workspace' AND workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
            match scope.fetch_optional(sql).await {
                Ok(Some(row)) => {
                    let node = DavNode::from_row(&row)?;
                    if super::jobs::is_extractable_dav_resource(&node.name, &node.content_type) {
                        return Ok(Some(node));
                    }
                    // Also allow Zotero/library archives explicitly linked to a visible
                    // `library_items` row (e.g. `Shared Library/<key>-<key>.zip`), while
                    // continuing to refuse arbitrary unlinked workspace files (`salary.csv`).
                    let mut linked =
                        scope.sql("SELECT 1 FROM library_items AS li WHERE li.dav_node_id = ");
                    linked.bind(Id(&node.id)).push(" AND ");
                    push_item_visible_sql(&mut linked, caller_id, workspace_id);
                    linked.push(" LIMIT 1");
                    if scope.fetch_optional(linked).await?.is_some() {
                        Ok(Some(node))
                    } else {
                        Ok(None)
                    }
                }
                Ok(None) | Err(StoreError::InvalidId(_)) => Ok(None),
                Err(err) => Err(err),
            }
        })
        .await
    }

    /// Atomically imports a batch of parsed `.bib`/`.ris` entries inside one transaction,
    /// deduplicating by DOI, citekey, or `item_key` and merging non-destructively.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn batch_import_bibliography_items(
        &self,
        owner_id: &str,
        workspace_id: &str,
        visibility: PaperVisibilityKind,
        entries: &[ParsedBibEntry],
    ) -> Result<BatchImportBibliographyResult, StoreError> {
        let mut valid: Vec<&ParsedBibEntry> = Vec::with_capacity(entries.len());
        let mut skipped = 0_u32;
        for entry in entries {
            if entry.title.is_none() && entry.doi.is_none() && entry.citekey.is_none() {
                skipped += 1;
            } else {
                valid.push(entry);
            }
        }
        if valid.is_empty() {
            return Ok(BatchImportBibliographyResult {
                skipped,
                ..BatchImportBibliographyResult::default()
            });
        }
        let default_vis = match visibility {
            PaperVisibilityKind::Owner => LibraryVisibility::Owner,
            PaperVisibilityKind::Workspace => LibraryVisibility::Workspace(workspace_id.to_owned()),
        };
        // The analysis is planned from an unheld read and done before the transaction, so
        // that no connection or item row is held while it runs; a plan the held read
        // changes is analyzed again inside.
        let unheld = self
            .with_conn(async |scope| bib_matches_in_tx(scope, owner_id, &valid).await)
            .await?;
        let planned = plan_bib_upserts(owner_id, &default_vis, &valid, unheld)?.upserts;
        let analyses: Vec<_> = planned
            .into_iter()
            .map(|upsert| {
                let analyzed = crate::paper::analyze_item_metadata(&upsert);
                (upsert, analyzed)
            })
            .collect();
        self.transaction(async |scope| {
            if let LibraryVisibility::Workspace(ref ws) = default_vis {
                let mut member = scope.sql(
                    "SELECT 1 FROM workspace_members AS wm \
                     JOIN workspaces AS w ON w.id = wm.workspace_id \
                     WHERE w.deleted_at IS NULL AND wm.workspace_id = ",
                );
                member
                    .bind(Id(ws))
                    .push_bind(" AND wm.user_id = ", Id(owner_id))
                    .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str());
                if !scope.exists(member).await? {
                    return Err(StoreError::not_found("workspace"));
                }
            }
            let existing = lock_existing_bib_matches_in_tx(scope, owner_id, &valid).await?;
            let plan = plan_bib_upserts(owner_id, &default_vis, &valid, existing)?;
            hold_library_item_rows_in_tx(scope, owner_id, &plan.upserts).await?;
            let mut view_keys: Vec<(ZoteroLibraryId, ZoteroItemKey)> = Vec::new();
            for (at, (upsert, origin)) in plan.upserts.into_iter().zip(plan.origins).enumerate() {
                let analyzed = match analyses.get(at) {
                    Some((planned, analyzed)) if *planned == upsert => analyzed.clone(),
                    _ => crate::paper::analyze_item_metadata(&upsert),
                };
                let stored = write_bib_item_row_in_tx(scope, &upsert, &analyzed, origin).await?;
                if view_keys.len() < 50 {
                    view_keys.push((stored.library_id, stored.item_key));
                }
            }
            let mut items = Vec::with_capacity(view_keys.len());
            for (lib_id, key) in view_keys {
                let mut sel = scope.sql([VISIBLE_SELECT, "WHERE li.owner_id = "]);
                sel.bind(Id(owner_id))
                    .push_bind(" AND li.library_id = ", lib_id.to_string())
                    .push_bind(" AND li.item_key = ", key.as_str());
                if let Some(row) = scope.fetch_optional(sel).await? {
                    items.push(decode_visible_item_row(&row)?);
                }
            }
            Ok(BatchImportBibliographyResult {
                imported: plan.imported,
                updated: plan.updated,
                skipped,
                left_shared: plan.left,
                items,
            })
        })
        .await
    }
}
