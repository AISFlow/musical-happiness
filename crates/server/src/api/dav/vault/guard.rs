//! Shared RFC 4918 preconditions (`If`, `If-Match`, `If-None-Match`), write-lock checks,
//! container scratch RBAC, and lock serialization helpers for `/dav/vault/**`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Href, IfHeader, LockScope, LockToken, PathMode, Precondition,
    Property, ResourceState, ResourceTag,
};

use super::VaultContext;
use crate::api::dav::origin::{DavRoute, parse_dav_uri};
use crate::api::dav::{
    DavReject, dav_error_response, dav_precondition_response, header_error_response, reject,
};
use crate::api::etag::if_none_match_matches;
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchError, ScratchKind, VaultLock, WriteLockScope,
    classify_scratch,
};
use crate::permissions::ContainerPermission;

/// Whether a scratch request reads or mutates a path inside a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScratchAccess {
    Read,
    Write,
}

/// Whether `headers` contains an `ETag` precondition (`If-Match` or bracketed `If` entity tag).
#[must_use]
pub(super) fn has_etag_precondition(headers: &HeaderMap) -> bool {
    headers.contains_key(IF_MATCH)
        || headers
            .get("if")
            .is_some_and(|raw| raw.as_bytes().contains(&b'['))
}

/// Whether `headers` needs the target resource's current strong `ETag` before mutating.
#[must_use]
pub(super) fn needs_target_etag(headers: &HeaderMap) -> bool {
    has_etag_precondition(headers) || headers.contains_key(IF_NONE_MATCH)
}

/// Enforces container existence (`404` for missing/inaccessible/Diary containers) and,
/// on mutating methods, `ContainerPermission::ManageCards` (`403` for `Viewer`/`Commenter`)
/// whenever a scratch path sits inside a container (`segments.len() >= 2` and `segments[0]`
/// is not root-level metadata like `.obsidian`, `.DS_Store`, or `._*`).
pub(super) async fn check_scratch_container_access(
    ctx: &VaultContext,
    segments: &[String],
    access: ScratchAccess,
) -> Result<(), DavReject> {
    if segments.len() < 2 || classify_scratch(&segments[..1]).is_some() {
        return Ok(());
    }
    let entry = ctx
        .vault
        .find_container(&segments[0])
        .await
        .map_err(|e| reject(e.into_response()))?
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
    if access == ScratchAccess::Write {
        let on = ctx
            .vault
            .app
            .reach(&ctx.vault.user_id, &entry.container.id)
            .await
            .map_err(|e| reject(e.into_response()))?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to write container scratch resource",
        )
        .map_err(|e| reject(e.into_response()))?;
    }
    Ok(())
}

/// Resolves the current unquoted strong `ETag` of a vault path (`None` for collections or
/// absent/inaccessible targets), used for tagged `<Resource-Tag>` `ETag` assertions in `If`.
pub(super) async fn resolve_vault_etag(
    ctx: &VaultContext,
    segments: &[String],
) -> Result<Option<String>, DavReject> {
    if segments.is_empty() {
        return Ok(None);
    }
    if classify_scratch(segments).is_some() {
        if segments.len() >= 2
            && classify_scratch(&segments[..1]).is_none()
            && ctx
                .vault
                .find_container(&segments[0])
                .await
                .map_err(|e| reject(e.into_response()))?
                .is_none()
        {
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
    if segments.len() < 2 {
        return Ok(None);
    }
    let Some(entry) = ctx
        .vault
        .find_container(&segments[0])
        .await
        .map_err(|e| reject(e.into_response()))?
    else {
        return Ok(None);
    };
    let rest = &segments[1..];
    if rest[0] == ATTACHMENTS_FOLDER {
        if rest.len() != 2 {
            return Ok(None);
        }
        let tree = ctx
            .vault
            .load_container_tree(entry, CollabFlush::Skip)
            .await
            .map_err(|e| reject(e.into_response()))?;
        return Ok(tree.find_attachment(&rest[1]).map(|a| a.etag.clone()));
    }
    let tree = ctx
        .vault
        .load_container_tree(entry, CollabFlush::Flush)
        .await
        .map_err(|e| reject(e.into_response()))?;
    if tree.find_folder(rest).is_some() {
        return Ok(None);
    }
    let Some(note) = tree.find_note(
        rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    ) else {
        return Ok(None);
    };
    let render_ctx = ctx
        .vault
        .prepare_render_context(&tree, &[note])
        .await
        .map_err(|e| reject(e.into_response()))?;
    Ok(Some(ctx.vault.render_note(&tree, note, &render_ctx).etag))
}

/// Evaluates an optional RFC 4918 `If` header against `target_path` (and optional `etag`)
/// plus any `<Resource-Tag>` URIs (resolving tagged resource `ETag` values when `[` is
/// present), returning all submitted lock token UUIDs or `412 Precondition Failed`.
pub(super) async fn evaluate_vault_if(
    ctx: &VaultContext,
    headers: &HeaderMap,
    target_path: &str,
    target_etag: Option<&str>,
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
        .covering_locks(ctx.key(target_path), &ctx.vault.user_id)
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
    for tag in parsed.resources() {
        let state = tagged_state_for_uri(ctx, headers, tag, etag_lookup).await?;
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
    let path = segs.join("/");
    let locks = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(&path), &ctx.vault.user_id)
        .iter()
        .filter_map(|l| LockToken::from_id(&l.token))
        .collect();
    let etag = if etag_lookup == TaggedEtagLookup::Resolve {
        resolve_vault_etag(ctx, &segs)
            .await?
            .and_then(|e| EntityTag::strong(&e).ok())
    } else {
        None
    };
    Ok((etag, locks))
}

/// Checks active write locks on `path`, requiring the lock owner to match the caller AND
/// the token to be submitted in `submitted_tokens`, returning `423 Locked` otherwise.
pub(super) fn check_vault_write_locks(
    ctx: &VaultContext,
    path: &str,
    scope: WriteLockScope,
    submitted_tokens: &[String],
) -> Result<(), DavReject> {
    if let Err((locked_path, locked_kind)) = ctx.vault.runtime().check_write_locks(
        ctx.key(path),
        &ctx.vault.user_id,
        scope,
        submitted_tokens,
    ) {
        let href = ctx.href_for_path(&locked_path, locked_kind)?;
        return Err(reject(dav_precondition_response(
            StatusCode::LOCKED,
            &Precondition::LockTokenSubmitted(href),
        )));
    }
    Ok(())
}

/// Enforces `If-Match` and `If-None-Match` preconditions for write requests (`412`).
pub(super) fn check_write_preconditions(
    headers: &HeaderMap,
    current_unquoted_etag: Option<&str>,
) -> Result<(), DavReject> {
    let current_quoted = current_unquoted_etag
        .and_then(|e| EntityTag::strong(e).ok())
        .map(|t| t.to_string());
    if headers.contains_key(IF_MATCH) {
        let Some(ref quoted) = current_quoted else {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        };
        if !if_match_matches(headers, quoted) {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        }
    }
    if headers.contains_key(IF_NONE_MATCH)
        && let Some(ref quoted) = current_quoted
        && if_none_match_matches(headers, quoted)
    {
        return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
    }
    Ok(())
}

/// Evaluates HTTP `If-Match` against `current_quoted_etag` (already surrounded in `"`).
pub(super) fn if_match_matches(headers: &HeaderMap, current_quoted_etag: &str) -> bool {
    let mut vals = headers.get_all(IF_MATCH).iter();
    let Some(first) = vals.next() else {
        return true;
    };
    std::iter::once(first)
        .chain(vals)
        .filter_map(|v| v.to_str().ok())
        .any(|list| {
            let trimmed = list.trim();
            trimmed == "*"
                || trimmed
                    .split(',')
                    .map(str::trim)
                    .any(|t| t == current_quoted_etag)
        })
}

/// Owned parts for serializing active in-memory vault locks into `<D:activelock>`.
pub(super) struct VaultLockParts {
    pub(super) depth: Depth,
    pub(super) owner: Option<Property>,
    pub(super) timeout: Duration,
    pub(super) token: LockToken,
    pub(super) root: Href,
}

impl VaultLockParts {
    pub(super) fn as_active(&self) -> ActiveLock<'_> {
        ActiveLock {
            scope: LockScope::Exclusive,
            depth: self.depth,
            owner: self.owner.as_ref(),
            timeout: self.timeout,
            token: &self.token,
            root: &self.root,
        }
    }
}

/// Converts active [`VaultLock`] records into protocol-level parts with trailing `/` on
/// collection lock roots.
pub(super) fn build_lock_parts(
    ctx: &VaultContext,
    locks: &[VaultLock],
    now: Instant,
) -> Vec<VaultLockParts> {
    locks
        .iter()
        .filter_map(|lock| {
            let token = LockToken::from_id(&lock.token)?;
            let owner = lock
                .owner_xml
                .as_deref()
                .and_then(|xml| Property::from_xml(xml).ok());
            let root = ctx.href_for_path(&lock.path, lock.kind).ok()?;
            Some(VaultLockParts {
                depth: lock.depth,
                owner,
                timeout: lock.remaining(now),
                token,
                root,
            })
        })
        .collect()
}

/// Maps a [`ScratchError`] into its RFC 4918 HTTP status response.
pub(super) fn scratch_err_response(err: ScratchError) -> Response {
    match err {
        ScratchError::TooLarge => dav_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "scratch payload exceeds in-memory quarantine limit",
        ),
        ScratchError::StorageFull => dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::SufficientDiskSpace,
        ),
        ScratchError::AlreadyExistsOrCollection => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        ScratchError::PreconditionFailed => StatusCode::PRECONDITION_FAILED.into_response(),
        ScratchError::NotFound => StatusCode::NOT_FOUND.into_response(),
    }
}
