//! Internal row decoding, locking, and transactional SQL helpers for `page_appearances`.

use fvoci_model::appearance::{
    AppearanceTargetKind, CoverKind, CoverMime, DEFAULT_COVER_POSITION, PageAppearance,
    ResolvedAppearancePut,
};

use crate::blobs;
use crate::containers;
use crate::dav::tree::BlobDeltas;
use crate::db::{Id, Ids, LockRank, OptId, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects;
use crate::storage_quota;

const PURGE_APPEARANCE_BATCH: usize = 500;

pub(super) struct StoredRow {
    pub(super) appearance: PageAppearance,
    pub(super) blob_id: Option<String>,
    pub(super) blob_size: i64,
}

const APPEARANCE_COLUMNS: &str = "workspace_id, target_kind, target_id, icon, cover_kind, \
    cover_preset, cover_blob_id, cover_size, cover_mime, cover_position, updated_at";

fn decode_stored_row(row: &Row) -> Result<StoredRow, StoreError> {
    let workspace_id = row.id(0)?;
    let target_kind: AppearanceTargetKind = row.text(1)?.parse().map_err(
        |e: fvoci_model::appearance::UnknownAppearanceTargetKind| StoreError::Corrupt {
            column: "target_kind",
            reason: e.to_string(),
        },
    )?;
    let target_id = row.id(2)?;
    let icon = row.opt_text(3)?;
    let cover_kind: CoverKind =
        row.text(4)?
            .parse()
            .map_err(
                |e: fvoci_model::appearance::UnknownCoverKind| StoreError::Corrupt {
                    column: "cover_kind",
                    reason: e.to_string(),
                },
            )?;
    let cover_preset = row
        .opt_text(5)?
        .map(|s| {
            s.parse()
                .map_err(
                    |e: fvoci_model::appearance::UnknownCoverPreset| StoreError::Corrupt {
                        column: "cover_preset",
                        reason: e.to_string(),
                    },
                )
        })
        .transpose()?;
    let blob_id = row.opt_id(6)?;
    let blob_size = row.int(7)?;
    let cover_mime = row
        .opt_text(8)?
        .map(|s| {
            s.parse().map_err(
                |e: fvoci_model::appearance::UnknownCoverMime| StoreError::Corrupt {
                    column: "cover_mime",
                    reason: e.to_string(),
                },
            )
        })
        .transpose()?;
    let pos_raw = row.smallint(9)?;
    let cover_position = u8::try_from(pos_raw).map_err(|_| StoreError::Corrupt {
        column: "cover_position",
        reason: format!("out-of-range cover_position {pos_raw}"),
    })?;
    let updated_at = row.time(10)?;
    Ok(StoredRow {
        appearance: PageAppearance {
            workspace_id,
            target_kind,
            target_id,
            icon,
            cover_kind,
            cover_preset,
            cover_mime,
            cover_position,
            updated_at,
        },
        blob_id,
        blob_size,
    })
}

pub(super) async fn read_stored_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    target_kind: AppearanceTargetKind,
    target_id: &str,
) -> Result<Option<StoredRow>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        APPEARANCE_COLUMNS,
        " FROM page_appearances WHERE org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push_bind(" AND target_kind = ", target_kind.as_str())
        .push_bind(" AND target_id = ", Id(target_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id));
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| decode_stored_row(&row))
        .transpose()
}

pub(super) async fn lock_target_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    target_kind: AppearanceTargetKind,
    target_id: &str,
) -> Result<(), StoreError> {
    match target_kind {
        AppearanceTargetKind::Container => {
            let mut sel = scope.sql("SELECT id FROM containers WHERE id = ");
            sel.bind(Id(target_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND is_builtin = ", false)
                .push_lock(scope.row_lock(LockRank::Container, target_id, RowLock::NoKeyUpdate));
            if !scope.exists(sel).await? {
                return Err(StoreError::not_found("container"));
            }
        }
        AppearanceTargetKind::Block => {
            let mut find = scope.sql(
                "SELECT c.id FROM blocks AS b JOIN containers AS c ON c.id = b.container_id \
                 WHERE b.id = ",
            );
            find.bind(Id(target_id))
                .push_bind(" AND c.workspace_id = ", Id(workspace_id))
                .push_bind(" AND c.is_builtin = ", false)
                .push(&scope.same_organization(&[("b", "c")]));
            let Some(container_id): Option<String> = scope.first(find).await? else {
                return Err(StoreError::not_found("block"));
            };
            if !containers::lock_container(scope, &container_id).await? {
                return Err(StoreError::not_found("block"));
            }
            let mut hold_b = scope.sql("SELECT id FROM blocks WHERE id = ");
            hold_b
                .bind(Id(target_id))
                .push_bind(" AND container_id = ", Id(&container_id))
                .push_lock(scope.row_lock(LockRank::Block, target_id, RowLock::NoKeyUpdate));
            if !scope.exists(hold_b).await? {
                return Err(StoreError::not_found("block"));
            }
        }
    }
    Ok(())
}

pub(super) async fn upsert_resolved_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    target_kind: AppearanceTargetKind,
    target_id: &str,
    resolved: ResolvedAppearancePut,
    kept_blob: Option<(&str, i64, CoverMime)>,
) -> Result<PageAppearance, StoreError> {
    // Only what reads as no appearance at all goes without a row: a cover position set
    // alone is kept, for the cover put on later.
    if resolved.icon.is_none()
        && resolved.cover_kind == CoverKind::None
        && resolved.cover_position == DEFAULT_COVER_POSITION
    {
        let mut del = scope.sql("DELETE FROM page_appearances WHERE org_id = ");
        del.changing_no_access()
            .bind(scope.org()?)
            .push_bind(" AND target_kind = ", target_kind.as_str())
            .push_bind(" AND target_id = ", Id(target_id))
            .push_bind(" AND workspace_id = ", Id(workspace_id));
        scope.execute(del).await?;
        return Ok(PageAppearance::empty(workspace_id, target_kind, target_id));
    }
    let now = scope.now_millis();
    let (blob_id, blob_size, blob_mime) = match (resolved.cover_kind, kept_blob) {
        (CoverKind::Blob, Some((id, size, mime))) => (Some(id), size, Some(mime)),
        _ => (None, 0, None),
    };
    let mut sql = scope.sql(
        "INSERT INTO page_appearances \
         (target_kind, target_id, workspace_id, icon, cover_kind, cover_preset, \
          cover_blob_id, cover_size, cover_mime, cover_position, updated_at) \
         VALUES (",
    );
    sql.changing_no_access()
        .bind(target_kind.as_str())
        .push_bind(", ", Id(target_id))
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Param::OptText(resolved.icon.clone()))
        .push_bind(", ", resolved.cover_kind.as_str())
        .push_bind(
            ", ",
            Param::OptText(resolved.cover_preset.map(|p| p.as_str().to_owned())),
        )
        .push_bind(", ", OptId(blob_id.unwrap_or_default()))
        .push_bind(", ", blob_size)
        .push_bind(
            ", ",
            Param::OptText(blob_mime.map(|m| m.as_str().to_owned())),
        )
        .push_bind(", ", i16::from(resolved.cover_position))
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, target_kind, target_id) DO UPDATE SET \
             icon = EXCLUDED.icon, \
             cover_kind = EXCLUDED.cover_kind, \
             cover_preset = EXCLUDED.cover_preset, \
             cover_blob_id = EXCLUDED.cover_blob_id, \
             cover_size = EXCLUDED.cover_size, \
             cover_mime = EXCLUDED.cover_mime, \
             cover_position = EXCLUDED.cover_position, \
             updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(PageAppearance {
        workspace_id: workspace_id.to_owned(),
        target_kind,
        target_id: target_id.to_owned(),
        icon: resolved.icon,
        cover_kind: resolved.cover_kind,
        cover_preset: resolved.cover_preset,
        cover_mime: blob_mime,
        cover_position: resolved.cover_position,
        updated_at: now,
    })
}

/// Deletes an appearance row inside `scope` and decrements any attached cover blob's
/// `ref_count` and `org_storage.used_bytes`. Must be called before `LockRank::Blob`.
pub(crate) async fn delete_appearance_in_tx(
    scope: &mut Scope<'_>,
    target_kind: AppearanceTargetKind,
    target_id: &str,
) -> Result<Vec<String>, StoreError> {
    let org = scope.org()?;
    let mut sel =
        scope.sql("SELECT cover_blob_id, cover_size FROM page_appearances WHERE org_id = ");
    sel.bind(org.clone())
        .push_bind(" AND target_kind = ", target_kind.as_str())
        .push_bind(" AND target_id = ", Id(target_id));
    let Some(row) = scope.fetch_optional(sel).await? else {
        return Ok(Vec::new());
    };
    let old_blob = row.opt_id(0)?;
    let old_size = row.int(1)?;
    let locked = match &old_blob {
        Some(blob_id) => blobs::lock_blobs_in_tx(scope, &[blob_id.as_str()]).await?,
        None => Vec::new(),
    };
    let mut del = scope.sql("DELETE FROM page_appearances WHERE org_id = ");
    del.changing_no_access()
        .bind(org)
        .push_bind(" AND target_kind = ", target_kind.as_str())
        .push_bind(" AND target_id = ", Id(target_id));
    scope.execute(del).await?;
    if let Some(blob_id) = old_blob {
        let doomed = blobs::apply_locked_deltas_in_tx(scope, &locked, &[(blob_id, None, -1)])
            .await?
            .unwrap_or_default();
        if old_size > 0 {
            storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
        }
        return Ok(doomed);
    }
    Ok(Vec::new())
}

/// Releases any appearance of a block deleted directly without entering `deleted_blocks`.
pub(crate) async fn forget_block_in_tx(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<(), StoreError> {
    let _ = delete_appearance_in_tx(scope, AppearanceTargetKind::Block, block_id).await?;
    Ok(())
}

/// Deletes every `page_appearances` row of a workspace being removed for good, returning
/// blob `ref_count` deltas and freed storage bytes for `trash::remove_containers`.
pub(crate) async fn take_workspace_appearances_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(BlobDeltas, i64), StoreError> {
    let mut del = scope.sql("DELETE FROM page_appearances WHERE org_id = ");
    del.changing_no_access()
        .bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push(" RETURNING cover_blob_id, cover_size");
    let mut deltas = Vec::new();
    let mut freed_bytes: i64 = 0;
    for row in scope.fetch_all(del).await? {
        if let Some(blob_id) = row.opt_id(0)? {
            deltas.push((blob_id, None, -1));
            freed_bytes = freed_bytes.saturating_add(row.int(1)?);
        }
    }
    Ok((deltas, freed_bytes))
}

/// Deletes `page_appearances` rows for the exact `(org_id, target_id)` containers and blocks
/// permanently removed by a Trash purge, probing `page_appearances_pkey` directly instead of
/// scanning the table, and returning blob deltas plus per-org freed bytes.
pub(crate) async fn take_purged_in_tx(
    scope: &mut Scope<'_>,
    containers: &[(Option<String>, String)],
    blocks: &[(Option<String>, String)],
) -> Result<(BlobDeltas, Vec<(Option<String>, i64)>), StoreError> {
    let mut deltas = Vec::new();
    let mut freed = Vec::new();
    take_kind_in_tx(
        scope,
        AppearanceTargetKind::Container,
        ("containers", "deleted_containers"),
        containers,
        &mut deltas,
        &mut freed,
    )
    .await?;
    take_kind_in_tx(
        scope,
        AppearanceTargetKind::Block,
        ("blocks", "deleted_blocks"),
        blocks,
        &mut deltas,
        &mut freed,
    )
    .await?;
    Ok((deltas, freed))
}

async fn take_kind_in_tx(
    scope: &mut Scope<'_>,
    kind: AppearanceTargetKind,
    (live_table, trash_table): (&'static str, &'static str),
    targets: &[(Option<String>, String)],
    deltas: &mut BlobDeltas,
    freed: &mut Vec<(Option<String>, i64)>,
) -> Result<(), StoreError> {
    if targets.is_empty() {
        return Ok(());
    }
    let org_col = loose_objects::org_column(scope);
    for batch in targets.chunks(PURGE_APPEARANCE_BATCH) {
        let mut sql = scope.sql("DELETE FROM page_appearances WHERE ");
        sql.changing_no_access();
        if org_col.is_some() {
            sql.push_bind("target_kind = ", kind.as_str())
                .push(" AND (org_id, target_id) IN (");
            for (idx, (org_id, target_id)) in batch.iter().enumerate() {
                sql.push(if idx == 0 { "(" } else { ", (" })
                    .bind(Id(org_id.as_deref().unwrap_or_default()))
                    .push_bind(", ", Id(target_id))
                    .push(")");
            }
            sql.push(")");
        } else {
            let ids: Vec<&str> = batch.iter().map(|(_, id)| id.as_str()).collect();
            sql.push_bind("org_id = ", scope.org()?)
                .push_bind(" AND target_kind = ", kind.as_str())
                .push_bind(" AND target_id = ANY(", Ids(&ids))
                .push(")");
        }
        sql.push([" AND NOT EXISTS (SELECT 1 FROM ", live_table, " AS l WHERE l.org_id = page_appearances.org_id AND l.id = page_appearances.target_id)"])
            .push([" AND NOT EXISTS (SELECT 1 FROM ", trash_table, " AS t WHERE t.org_id = page_appearances.org_id AND t.id = page_appearances.target_id) RETURNING cover_blob_id, cover_size"]);
        if let Some(col) = org_col {
            sql.push([", ", col]);
        }
        for row in scope.fetch_all(sql).await? {
            if let Some(blob_id) = row.opt_id(0)? {
                let size = row.int(1)?;
                let org_id = org_col.map(|_| row.id(2)).transpose()?;
                deltas.push((blob_id, org_id.clone(), -1));
                if size > 0 {
                    freed.push((org_id, size));
                }
            }
        }
    }
    Ok(())
}
