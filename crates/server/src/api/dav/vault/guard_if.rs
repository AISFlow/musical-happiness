//! RFC 4918 `If` header evaluation with bounded `<Resource-Tag>` `ETag` lookups and
//! per-request container-tree caching for `/dav/vault/**`.

use std::collections::{BTreeMap, HashMap};

use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use fvoci_webdav::{EntityTag, IfHeader, LockToken, PathMode, ResourceState, ResourceTag};

use super::VaultContext;
use crate::api::dav::origin::{DavRoute, parse_dav_uri};
use crate::api::dav::{DavReject, dav_error_response, header_error_response, reject};
use crate::app::dav_vault::lock_path::{LockPath, is_root_metadata};
use crate::app::dav_vault::tree::{ContainerTree, VaultContainerEntry};
use crate::app::dav_vault::{ATTACHMENTS_FOLDER, CollabFlush, ScratchKind, classify_scratch};

/// Maximum distinct `<Resource-Tag>` `ETag` resolutions permitted in one `If` header.
const MAX_TAGGED_ETAG_LOOKUPS: usize = 8;

/// Per-request cache shared across tagged `<Resource-Tag>` `ETag` resolutions in one `If` header.
#[derive(Default)]
struct IfEvalCache {
    containers: Option<Vec<VaultContainerEntry>>,
    trees: HashMap<String, Option<ContainerTree>>,
    etag_lookups: usize,
}

impl IfEvalCache {
    async fn find_container(
        &mut self,
        ctx: &VaultContext,
        folder_name: &str,
    ) -> Result<Option<VaultContainerEntry>, DavReject> {
        if self.containers.is_none() {
            let list = ctx
                .vault
                .list_containers()
                .await
                .map_err(|e| reject(e.into_response()))?;
            self.containers = Some(list);
        }
        Ok(self
            .containers
            .as_ref()
            .and_then(|list| list.iter().find(|c| c.folder_name == folder_name).cloned()))
    }

    /// [`VaultContext::container_of`] with the containers asked for once.
    async fn container_of(
        &mut self,
        ctx: &VaultContext,
        segments: &[String],
    ) -> Result<Option<VaultContainerEntry>, DavReject> {
        match segments.first() {
            Some(folder) if !is_root_metadata(segments) => self.find_container(ctx, folder).await,
            _ => Ok(None),
        }
    }

    /// [`VaultContext::resolve_lock_path`] with what this has loaded.
    async fn lock_path_of(
        &mut self,
        ctx: &VaultContext,
        segments: &[String],
        flush: CollabFlush,
    ) -> Result<LockPath, DavReject> {
        let container = self.container_of(ctx, segments).await?;
        if let Some(entry) = &container
            && let [folder, rest @ ..] = segments
            && ctx.vault.is_put_alias(&entry.container.id, rest)
            && let Some(tree) = self.load_tree(ctx, folder, flush).await?
        {
            return Ok(ctx.vault.lock_path_of(tree, rest));
        }
        Ok(LockPath::resolve(segments, container.as_ref()))
    }

    async fn load_tree(
        &mut self,
        ctx: &VaultContext,
        folder_name: &str,
        flush: CollabFlush,
    ) -> Result<Option<&ContainerTree>, DavReject> {
        if !self.trees.contains_key(folder_name) {
            let loaded = match self.find_container(ctx, folder_name).await? {
                Some(entry) => Some(
                    ctx.vault
                        .load_container_tree(entry, flush)
                        .await
                        .map_err(|e| reject(e.into_response()))?,
                ),
                None => None,
            };
            self.trees.insert(folder_name.to_owned(), loaded);
        }
        Ok(self.trees.get(folder_name).and_then(Option::as_ref))
    }
}

/// Resolves the current unquoted strong `ETag` of a vault path (`None` for collections or
/// absent/inaccessible targets), used for `LOCK` and tagged `<Resource-Tag>` `If` checks.
pub(super) async fn resolve_vault_etag(
    ctx: &VaultContext,
    segments: &[String],
    flush: CollabFlush,
) -> Result<Option<String>, DavReject> {
    let mut cache = IfEvalCache::default();
    resolve_vault_etag_cached(ctx, segments, flush, &mut cache).await
}

async fn resolve_vault_etag_cached(
    ctx: &VaultContext,
    segments: &[String],
    flush: CollabFlush,
    cache: &mut IfEvalCache,
) -> Result<Option<String>, DavReject> {
    if segments.is_empty() {
        return Ok(None);
    }
    if classify_scratch(segments).is_some() {
        let is_in_container = cache.container_of(ctx, segments).await?.is_some();
        let is_root_container = segments.len() == 1 && is_in_container;
        if !is_root_container {
            if segments.len() >= 2 && !is_in_container && !is_root_metadata(segments) {
                return Ok(None);
            }
            let path = segments.join("/");
            return Ok(ctx
                .vault
                .runtime()
                .get_scratch(ctx.scratch_key(&path))
                .and_then(|entry| match entry.kind {
                    ScratchKind::Resource { etag, .. } => Some(etag),
                    ScratchKind::Collection => None,
                }));
        }
    }
    if segments.len() < 2 {
        return Ok(None);
    }
    let rest = &segments[1..];
    let effective_flush = if rest[0] == ATTACHMENTS_FOLDER {
        CollabFlush::Skip
    } else {
        flush
    };
    let Some(tree) = cache.load_tree(ctx, &segments[0], effective_flush).await? else {
        return Ok(None);
    };
    if rest[0] == ATTACHMENTS_FOLDER {
        return Ok((rest.len() == 2)
            .then(|| tree.find_attachment(&rest[1]).map(|a| a.etag.clone()))
            .flatten());
    }
    if tree.find_folder(rest).is_some() {
        return Ok(None);
    }
    let Some(note) = ctx.vault.find_note(tree, rest) else {
        return Ok(None);
    };
    let render_ctx = ctx
        .vault
        .prepare_render_context(tree, &[note])
        .await
        .map_err(|e| reject(e.into_response()))?;
    Ok(Some(ctx.vault.render_note(tree, note, &render_ctx).etag))
}

/// Evaluates an optional RFC 4918 `If` header against `target` (and optional `etag`)
/// plus any `<Resource-Tag>` URIs (capping distinct tagged `ETag` lookups at
/// [`MAX_TAGGED_ETAG_LOOKUPS`] and reusing loaded container trees), returning all submitted
/// lock token UUIDs or `400`/`412`.
pub(super) async fn evaluate_vault_if(
    ctx: &VaultContext,
    headers: &HeaderMap,
    target: &LockPath,
    target_etag: Option<&str>,
    flush: CollabFlush,
) -> Result<Vec<String>, DavReject> {
    let Some(raw) = headers.get("if") else {
        return Ok(Vec::new());
    };
    let raw_bytes = raw.as_bytes();
    let parsed =
        IfHeader::try_from(raw_bytes).map_err(|err| reject(header_error_response(&err)))?;
    let req_locks: Vec<LockToken> = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(&target.key()), &ctx.vault.user_id)
        .iter()
        .filter_map(|l| LockToken::from_id(&l.token))
        .collect();
    let req_etag = target_etag.and_then(|e| EntityTag::strong(e).ok());
    let etag_lookup = if raw_bytes.contains(&b'[') {
        TaggedEtagLookup::Resolve
    } else {
        TaggedEtagLookup::Skip
    };

    let mut tagged: BTreeMap<String, (Option<EntityTag>, Vec<LockToken>)> = BTreeMap::new();
    let mut cache = IfEvalCache::default();
    for tag in parsed.resources() {
        if tagged.contains_key(tag.as_str()) {
            continue;
        }
        let state = tagged_state_for_uri(ctx, headers, tag, etag_lookup, flush, &mut cache).await?;
        tagged.insert(tag.as_str().to_owned(), state);
    }
    let holds = parsed.evaluate(|tag| match tag {
        None => ResourceState {
            etag: req_etag.as_ref(),
            locks: &req_locks,
        },
        Some(t) => match tagged.get(t.as_str()) {
            Some((etag, locks)) => ResourceState {
                etag: etag.as_ref(),
                locks,
            },
            None => ResourceState::default(),
        },
    });
    if !holds {
        return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
    }
    Ok(parsed.submitted().map(|t| t.id().to_owned()).collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaggedEtagLookup {
    Resolve,
    Skip,
}

async fn tagged_state_for_uri(
    ctx: &VaultContext,
    headers: &HeaderMap,
    tag: &ResourceTag,
    etag_lookup: TaggedEtagLookup,
    flush: CollabFlush,
    cache: &mut IfEvalCache,
) -> Result<(Option<EntityTag>, Vec<LockToken>), DavReject> {
    let Ok(route) = parse_dav_uri(
        &ctx.root_app,
        headers,
        ctx.peer,
        tag.as_str(),
        PathMode::Lookup,
    ) else {
        return Ok((None, Vec::new()));
    };
    let segs = match route {
        DavRoute::VaultPersonal(s) if ctx.is_personal => s,
        DavRoute::VaultWorkspace {
            workspace_id,
            segments,
        } if !ctx.is_personal && workspace_id == ctx.vault.workspace_id => segments,
        _ => return Ok((None, Vec::new())),
    };
    let lock_path = cache.lock_path_of(ctx, &segs, flush).await?;
    let locks = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(&lock_path.key()), &ctx.vault.user_id)
        .iter()
        .filter_map(|l| LockToken::from_id(&l.token))
        .collect();
    let etag = if etag_lookup == TaggedEtagLookup::Resolve {
        cache.etag_lookups += 1;
        if cache.etag_lookups > MAX_TAGGED_ETAG_LOOKUPS {
            return Err(reject(dav_error_response(
                StatusCode::BAD_REQUEST,
                "If header exceeds maximum tagged resource ETag lookups",
            )));
        }
        resolve_vault_etag_cached(ctx, &segs, flush, cache)
            .await?
            .and_then(|e| EntityTag::strong(&e).ok())
    } else {
        None
    };
    Ok((etag, locks))
}
