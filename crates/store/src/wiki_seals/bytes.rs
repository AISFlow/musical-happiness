//! Batched attachment retention checks and sealed byte resolution for `wiki_revision_seals`.

use std::collections::{HashMap, HashSet};

use fvoci_model::wiki_seal::SealedAttachment;

use super::SealedBytes;
use crate::db::{Id, Ids, Param, Scope};
use crate::error::StoreError;

/// Whether every file version `attachments` names is still kept in `wiki_id`: as the
/// file's newest version, or as a row of its versions.
pub(super) async fn attachments_kept(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    attachments: &[SealedAttachment],
) -> Result<bool, StoreError> {
    if attachments.is_empty() {
        return Ok(true);
    }
    let org = scope.org()?;
    let file_ids: Vec<&str> = attachments.iter().map(|a| a.file_id.as_str()).collect();
    let mut sql = scope.sql("SELECT id, version, blob_id FROM files WHERE org_id = ");
    sql.bind(org.clone())
        .push_bind(" AND container_id = ", Id(wiki_id))
        .push_bind(" AND id = ANY(", Ids(&file_ids))
        .push(") UNION ALL SELECT file_id, version, blob_id FROM file_versions WHERE org_id = ")
        .bind(org)
        .push_bind(" AND file_id = ANY(", Ids(&file_ids))
        .push(")");
    let mut kept = HashSet::new();
    for row in scope.fetch_all(sql).await? {
        kept.insert((row.id(0)?, row.int(1)?, row.opt_id(2)?));
    }
    Ok(attachments.iter().all(|attachment| {
        kept.contains(&(
            attachment.file_id.clone(),
            attachment.file_version,
            attachment.blob_id.clone(),
        ))
    }))
}

pub(super) async fn resolve_sealed_bytes_batch(
    scope: &mut Scope<'_>,
    attachments: &[SealedAttachment],
) -> Result<Vec<SealedBytes>, StoreError> {
    let org = scope.org()?;
    let mut blob_digests: Vec<Vec<u8>> = Vec::new();
    let mut loose_ids: Vec<&str> = Vec::new();
    for att in attachments {
        if att.blob_id.is_some() {
            if let Some(bytes) = sha256_bytes(&att.sha256) {
                blob_digests.push(bytes);
            }
        } else {
            loose_ids.push(att.file_id.as_str());
        }
    }
    let mut live_blobs: HashSet<Vec<u8>> = HashSet::new();
    if !blob_digests.is_empty() {
        let mut sql = scope.sql("SELECT sha256 FROM blobs WHERE org_id = ");
        sql.bind(org.clone())
            .push(" AND ref_count > 0 AND sha256 IN (")
            .bind_list(blob_digests.into_iter().map(Param::Bytes))
            .push(")");
        for row in scope.fetch_all(sql).await? {
            live_blobs.insert(row.bytes(0)?);
        }
    }
    let mut loose_paths: HashMap<(String, i64), String> = HashMap::new();
    if !loose_ids.is_empty() {
        let mut sql = scope.sql("SELECT file_id, version, path FROM file_versions WHERE org_id = ");
        sql.bind(org.clone())
            .push_bind(" AND file_id = ANY(", Ids(&loose_ids))
            .push(") UNION ALL SELECT id, version, path FROM files WHERE org_id = ")
            .bind(org)
            .push_bind(" AND id = ANY(", Ids(&loose_ids))
            .push(")");
        for row in scope.fetch_all(sql).await? {
            loose_paths
                .entry((row.id(0)?, row.int(1)?))
                .or_insert(row.text(2)?);
        }
    }
    Ok(attachments
        .iter()
        .map(|att| {
            if att.blob_id.is_some() {
                if sha256_bytes(&att.sha256).is_some_and(|d| live_blobs.contains(&d)) {
                    SealedBytes::Blob
                } else {
                    SealedBytes::Missing
                }
            } else {
                match loose_paths.get(&(att.file_id.clone(), att.file_version)) {
                    Some(path) => SealedBytes::Loose(path.clone()),
                    None => SealedBytes::Missing,
                }
            }
        })
        .collect())
}

/// The 32 bytes a lowercase hex SHA-256 spells, if it spells them.
fn sha256_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64 {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}
