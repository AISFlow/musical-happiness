//! Card and wiki page citations (`paper_citations`) and permission-filtered Lab Citation
//! Backlinks. Citations are restricted to live board cards and wiki pages; diaries are
//! never citable and never appear in backlinks.

use std::collections::HashMap;

use fvoci_model::dav::library_item::{LibraryAuthor, ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::paper::{
    CITATION_QUOTE_MAX_CHARS, CitationTargetKind, PAPER_MAX_PAGE_NUMBER, PaperBacklinkView,
    PaperCitationView,
};
use fvoci_model::{BlockType, ContainerKind, WorkspaceRole, new_id};
use unicode_normalization::UnicodeNormalization as _;

use super::items::{decode_backlink_row, parse_opt_authors, push_item_visible_sql};
use super::jobs::is_extractable_dav_resource;
use crate::Store;
use crate::db::{Id, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;

/// Validated input for [`Store::create_paper_citation`].
#[derive(Debug, Clone)]
pub struct NewPaperCitation<'a> {
    /// Citing container UUID (must be a live `board` or `wiki`).
    pub container_id: &'a str,
    /// Citing block UUID (must be a live `card` or `page` inside `container_id`).
    pub block_id: &'a str,
    /// Optional referenced `library_items` key tuple `(owner_id, library_id, item_key)`.
    pub item_ref: Option<(&'a str, ZoteroLibraryId, &'a ZoteroItemKey)>,
    /// Optional referenced `dav_nodes` UUID.
    pub dav_node_id: Option<&'a str>,
    /// Optional 1-based page number (`1..=100_000`).
    pub page_number: Option<u32>,
    /// Optional bounded quote (`<= 2,000` chars).
    pub quote: Option<&'a str>,
    /// Authenticated caller user UUID creating the citation.
    pub actor_id: &'a str,
    /// Active workspace UUID for checking caller visibility of the cited source.
    pub workspace_id: &'a str,
    /// Active workspace role of the caller (`WorkspaceRole::Guest` forbids accessing
    /// workspace-scoped `library_items` / `dav_nodes`).
    pub actor_role: WorkspaceRole,
}

#[derive(Default)]
struct CitationSnapshot {
    item_owner_id: Option<String>,
    item_library_id: Option<String>,
    item_key: Option<String>,
    dav_node_id: Option<String>,
    title: String,
    authors: Option<Vec<LibraryAuthor>>,
    year: Option<i32>,
    doi: Option<String>,
    venue: Option<String>,
    citekey: Option<String>,
}

async fn resolve_target_kind_in_tx(
    scope: &mut Scope<'_>,
    container_id: &str,
    block_id: &str,
) -> Result<CitationTargetKind, StoreError> {
    let mut sql = scope.sql(
        "SELECT c.kind, b.type FROM containers AS c \
         JOIN blocks AS b ON b.org_id = c.org_id AND b.container_id = c.id WHERE c.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND c.id = ", Id(container_id))
        .push_bind(" AND b.id = ", Id(block_id));
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("block"))?;
    let (container_kind, block_type) = (row.text(0)?, row.text(1)?);
    if container_kind == ContainerKind::Board.as_str() && block_type == BlockType::Card.as_str() {
        Ok(CitationTargetKind::Card)
    } else if container_kind == ContainerKind::Wiki.as_str()
        && block_type == BlockType::Page.as_str()
    {
        Ok(CitationTargetKind::WikiPage)
    } else {
        Err(StoreError::InvalidInput(
            "citations may only be attached to board cards or wiki pages",
        ))
    }
}

async fn resolve_item_snapshot_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_id: ZoteroLibraryId,
    item_key: &ZoteroItemKey,
    input: &NewPaperCitation<'_>,
) -> Result<CitationSnapshot, StoreError> {
    let mut sql = scope.sql(
        "SELECT li.title, li.authors, li.year, li.doi, li.venue, li.citekey, \
         n.id, n.name FROM library_items AS li \
         LEFT JOIN dav_nodes AS n ON n.org_id = li.org_id AND n.id = li.dav_node_id \
         AND n.deleted_at IS NULL WHERE li.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND li.owner_id = ", Id(owner_id))
        .push_bind(" AND li.library_id = ", lib_id.to_string())
        .push_bind(" AND li.item_key = ", item_key.as_str());
    if input.actor_role == WorkspaceRole::Guest {
        sql.push_bind(" AND li.owner_id = ", Id(input.actor_id))
            .push(" AND li.visibility = 'owner'");
    } else {
        sql.push(" AND ");
        push_item_visible_sql(&mut sql, input.actor_id, input.workspace_id);
    }
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Err(StoreError::not_found("library_item"));
    };
    let authors = parse_opt_authors(&row, 1, "authors")?;
    let citekey = row.opt_text(5)?;
    let title = row
        .opt_text(0)?
        .filter(|t| !t.trim().is_empty())
        .or(row.opt_text(7)?)
        .or_else(|| citekey.clone())
        .unwrap_or_else(|| item_key.as_str().to_owned());
    Ok(CitationSnapshot {
        item_owner_id: Some(owner_id.to_owned()),
        item_library_id: Some(lib_id.to_string()),
        item_key: Some(item_key.as_str().to_owned()),
        dav_node_id: row.opt_id(6)?,
        title,
        authors,
        year: row.opt_int32(2)?,
        doi: row.opt_text(3)?,
        venue: row.opt_text(4)?,
        citekey,
    })
}

async fn resolve_source_snapshot_in_tx(
    scope: &mut Scope<'_>,
    input: &NewPaperCitation<'_>,
) -> Result<CitationSnapshot, StoreError> {
    if let Some((owner_id, lib_id, item_key)) = input.item_ref {
        return resolve_item_snapshot_in_tx(scope, owner_id, lib_id, item_key, input).await;
    }
    let dav_node_id = input.dav_node_id.ok_or(StoreError::InvalidInput(
        "citation must reference either a library item or a DAV file",
    ))?;
    let mut sql = scope.sql("SELECT name, content_type FROM dav_nodes WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND deleted_at IS NULL AND id = ", Id(dav_node_id))
        .push(" AND kind = 'resource' AND NOT is_metadata_hidden AND (")
        .push_bind(
            "(root_kind = 'personal' AND owner_id = ",
            Id(input.actor_id),
        );
    if input.actor_role == WorkspaceRole::Guest {
        sql.push("))");
    } else {
        sql.push_bind(
            ") OR (root_kind = 'workspace' AND workspace_id = ",
            Id(input.workspace_id),
        )
        .push("))");
    }
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("dav_node"))?;
    let (name, content_type) = (row.text(0)?, row.text(1)?);
    if !is_extractable_dav_resource(&name, &content_type) {
        return Err(StoreError::not_found("dav_node"));
    }
    let title = if name.trim().is_empty() {
        "Untitled file".to_owned()
    } else {
        name
    };
    Ok(CitationSnapshot {
        dav_node_id: Some(dav_node_id.to_owned()),
        title,
        ..CitationSnapshot::default()
    })
}

pub(super) fn parse_target_kind(row: &Row, idx: usize) -> Result<CitationTargetKind, StoreError> {
    row.text(idx)?.parse().map_err(|_| StoreError::Corrupt {
        column: "target_kind",
        reason: "unknown target_kind".to_owned(),
    })
}

fn decode_citation_view(row: &Row) -> Result<PaperCitationView, StoreError> {
    let target_kind = parse_target_kind(row, 3)?;
    let can_see_item = row.bool(17)?;
    let can_open_file = row.bool(18)?;
    let (owner_id, library_id, item_key) = if can_see_item {
        (row.opt_id(4)?, row.opt_text(5)?, row.opt_text(6)?)
    } else {
        (None, None, None)
    };
    let dav_node_id = if can_open_file { row.opt_id(7)? } else { None };
    let block_id = row.id(2)?;
    Ok(PaperCitationView {
        id: row.id(0)?,
        card_id: (target_kind == CitationTargetKind::Card).then(|| block_id.clone()),
        container_id: row.id(1)?,
        block_id,
        target_kind,
        owner_id,
        library_id,
        item_key,
        dav_node_id,
        page: row.opt_int32(8)?.and_then(|p| u32::try_from(p).ok()),
        quote: row.opt_text(9)?,
        // The name of a file cited alone is the file's: told only to who may open it.
        title: if can_open_file || row.opt_text(6)?.is_some() {
            row.opt_text(10)?
        } else {
            None
        },
        authors: parse_opt_authors(row, 11, "snapshot_authors")?,
        year: row.opt_int32(12)?,
        doi: row.opt_text(13)?,
        venue: row.opt_text(14)?,
        citekey: row.opt_text(15)?,
        can_open_file,
        created_at: row.time(16)?,
    })
}

impl Store {
    /// Creates a citation on a board card or wiki page referencing a visible library item
    /// or WebDAV file. Never permits citations on diaries.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn create_paper_citation(
        &self,
        input: &NewPaperCitation<'_>,
    ) -> Result<PaperCitationView, StoreError> {
        if input
            .page_number
            .is_some_and(|p| p == 0 || p > PAPER_MAX_PAGE_NUMBER)
        {
            return Err(StoreError::InvalidInput("page_number out of bounds"));
        }
        let clean_quote = input
            .quote
            .map(|q| q.trim().nfc().collect::<String>())
            .filter(|q| !q.is_empty());
        if clean_quote
            .as_ref()
            .is_some_and(|q| q.chars().count() > CITATION_QUOTE_MAX_CHARS)
        {
            return Err(StoreError::InvalidInput(
                "citation quote exceeds 2000 chars",
            ));
        }
        self.transaction(async |scope| {
            let target_kind =
                resolve_target_kind_in_tx(scope, input.container_id, input.block_id).await?;
            let snap = resolve_source_snapshot_in_tx(scope, input).await?;
            let (id, now) = (new_id(), scope.now_millis());
            let mut ins = scope.sql(
                "INSERT INTO paper_citations \
                 (id, container_id, block_id, target_kind, item_owner_id, item_library_id, \
                  item_key, dav_node_id, page_number, quote, snapshot_title, snapshot_authors, \
                  snapshot_year, snapshot_doi, snapshot_venue, snapshot_citekey, created_by, \
                  created_at, updated_at) VALUES (",
            );
            ins.bind(Id(&id))
                .push_bind(", ", Id(input.container_id))
                .push_bind(", ", Id(input.block_id))
                .push_bind(", ", target_kind.as_str())
                .push_bind(
                    ", ",
                    OptId(snap.item_owner_id.as_deref().unwrap_or_default()),
                )
                .push_bind(", ", Param::OptText(snap.item_library_id.clone()))
                .push_bind(", ", Param::OptText(snap.item_key.clone()))
                .push_bind(", ", OptId(snap.dav_node_id.as_deref().unwrap_or_default()))
                .push_bind(
                    ", ",
                    Param::OptInt32(input.page_number.and_then(|p| i32::try_from(p).ok())),
                )
                .push_bind(", ", Param::OptText(clean_quote.clone()))
                .push_bind(", ", &snap.title)
                .push_bind(", ", Param::opt_jsonb(snap.authors.as_ref())?)
                .push_bind(", ", Param::OptInt32(snap.year))
                .push_bind(", ", Param::OptText(snap.doi.clone()))
                .push_bind(", ", Param::OptText(snap.venue.clone()))
                .push_bind(", ", Param::OptText(snap.citekey.clone()))
                .push_bind(", ", Id(input.actor_id))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(ins).await?;
            let is_guest = input.actor_role == WorkspaceRole::Guest;
            let (owner_id, library_id, item_key, dav_node_id) = if is_guest {
                (None, None, None, None)
            } else {
                (
                    snap.item_owner_id,
                    snap.item_library_id,
                    snap.item_key,
                    snap.dav_node_id,
                )
            };
            let can_open_file = !is_guest && dav_node_id.is_some();
            Ok(PaperCitationView {
                id,
                card_id: (target_kind == CitationTargetKind::Card)
                    .then(|| input.block_id.to_owned()),
                container_id: input.container_id.to_owned(),
                block_id: input.block_id.to_owned(),
                target_kind,
                owner_id,
                library_id,
                item_key,
                dav_node_id,
                page: input.page_number,
                quote: clean_quote,
                title: Some(snap.title),
                authors: snap.authors,
                year: snap.year,
                doi: snap.doi,
                venue: snap.venue,
                citekey: snap.citekey,
                can_open_file,
                created_at: now,
            })
        })
        .await
    }

    /// Lists all citations attached to `(container_id, block_id)`, redacting private
    /// item/DAV IDs when invisible to `caller_id` (and always setting `can_open_file = false`
    /// for workspace guests or metadata-only citations with no backing file).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_citations_for_block(
        &self,
        caller_id: &str,
        workspace_id: &str,
        container_id: &str,
        block_id: &str,
        viewer_role: WorkspaceRole,
    ) -> Result<Vec<PaperCitationView>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT pc.id, pc.container_id, pc.block_id, pc.target_kind, \
                 pc.item_owner_id, pc.item_library_id, pc.item_key, \
                 COALESCE(li.dav_node_id, pc.dav_node_id), pc.page_number, pc.quote, \
                 pc.snapshot_title, pc.snapshot_authors, pc.snapshot_year, \
                 pc.snapshot_doi, pc.snapshot_venue, pc.snapshot_citekey, pc.created_at, ",
            );
            if viewer_role == WorkspaceRole::Guest {
                sql.push("false AS can_see_item, false AS can_open_file");
            } else {
                sql.push("(li.item_key IS NOT NULL AND ");
                push_item_visible_sql(&mut sql, caller_id, workspace_id);
                sql.push(
                    ") AS can_see_item, (dn.id IS NOT NULL AND NOT dn.is_metadata_hidden AND \
                     ((dn.root_kind = 'personal' AND dn.owner_id = ",
                )
                .bind(Id(caller_id))
                .push_bind(
                    ") OR (dn.root_kind = 'workspace' AND dn.workspace_id = ",
                    Id(workspace_id),
                )
                .push(")) AND (li.item_key IS NULL OR ");
                push_item_visible_sql(&mut sql, caller_id, workspace_id);
                sql.push(")) AS can_open_file");
            }
            sql.push(
                " FROM paper_citations AS pc \
                 LEFT JOIN library_items AS li ON li.org_id = pc.org_id \
                   AND li.owner_id = pc.item_owner_id AND li.library_id = pc.item_library_id \
                   AND li.item_key = pc.item_key \
                 LEFT JOIN dav_nodes AS dn ON dn.org_id = pc.org_id \
                   AND dn.id = COALESCE(li.dav_node_id, pc.dav_node_id) \
                   AND dn.deleted_at IS NULL \
                 WHERE pc.org_id = ",
            )
            .bind(scope.org()?)
            .push_bind(" AND pc.container_id = ", Id(container_id))
            .push_bind(" AND pc.block_id = ", Id(block_id))
            .push(" ORDER BY pc.created_at ASC, pc.id ASC");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(decode_citation_view)
                .collect()
        })
        .await
    }

    /// Deletes one citation belonging to `(container_id, block_id)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn delete_paper_citation(
        &self,
        container_id: &str,
        block_id: &str,
        citation_id: &str,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM paper_citations WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(citation_id))
                .push_bind(" AND container_id = ", Id(container_id))
                .push_bind(" AND block_id = ", Id(block_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Lists Lab Citation Backlinks restricted to live non-diary containers in `readable_container_ids`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_paper_backlinks(
        &self,
        item_ref: Option<(&str, ZoteroLibraryId, &ZoteroItemKey)>,
        dav_node_id: Option<&str>,
        readable_container_ids: &[String],
    ) -> Result<Vec<PaperBacklinkView>, StoreError> {
        if readable_container_ids.is_empty() || (item_ref.is_none() && dav_node_id.is_none()) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT pc.id, c.workspace_id, c.id, c.title, b.id, b.title, \
                 pc.target_kind, pc.page_number::bigint, pc.quote, pc.created_at \
                 FROM paper_citations AS pc \
                 JOIN containers AS c ON c.org_id = pc.org_id AND c.id = pc.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 JOIN blocks AS b ON b.org_id = pc.org_id AND b.id = pc.block_id \
                 WHERE pc.org_id = ",
            );
            sql.bind(scope.org()?)
                .push(" AND w.deleted_at IS NULL AND c.kind IN ('board', 'wiki') AND pc.container_id IN (")
                .bind_list(readable_container_ids.iter().map(|id| Id(id)))
                .push(") AND (");
            if let Some((owner_id, lib_id, item_key)) = item_ref {
                sql.push_bind("(pc.item_owner_id = ", Id(owner_id))
                    .push_bind(" AND pc.item_library_id = ", lib_id.to_string())
                    .push_bind(" AND pc.item_key = ", item_key.as_str())
                    .push(")");
                if let Some(nid) = dav_node_id {
                    sql.push_bind(" OR pc.dav_node_id = ", Id(nid));
                }
            } else if let Some(nid) = dav_node_id {
                sql.push_bind("pc.dav_node_id = ", Id(nid));
            }
            sql.push(") ORDER BY pc.created_at DESC, pc.id DESC LIMIT 200");
            scope.fetch_all(sql).await?.iter().map(decode_backlink_row).collect()
        })
        .await
    }

    /// Counts readable backlinks grouped by `(item_owner_id, item_library_id, item_key)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn count_paper_backlinks_by_item(
        &self,
        readable_container_ids: &[String],
    ) -> Result<HashMap<(String, String, String), u32>, StoreError> {
        if readable_container_ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT pc.item_owner_id, pc.item_library_id, pc.item_key, count(*)::bigint \
                 FROM paper_citations AS pc \
                 JOIN containers AS c ON c.org_id = pc.org_id AND c.id = pc.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 JOIN blocks AS b ON b.org_id = pc.org_id AND b.id = pc.block_id \
                 WHERE pc.org_id = ",
            );
            sql.bind(scope.org()?)
                .push(
                    " AND w.deleted_at IS NULL AND c.kind IN ('board', 'wiki') \
                       AND pc.item_key IS NOT NULL AND pc.container_id IN (",
                )
                .bind_list(readable_container_ids.iter().map(|id| Id(id)))
                .push(") GROUP BY pc.item_owner_id, pc.item_library_id, pc.item_key");
            scope
                .fetch_all(sql)
                .await?
                .into_iter()
                .map(|row| {
                    let cnt = u32::try_from(row.int(3)?.max(0)).unwrap_or(u32::MAX);
                    Ok(((row.id(0)?, row.text(1)?, row.text(2)?), cnt))
                })
                .collect()
        })
        .await
    }
}
