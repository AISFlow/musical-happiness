//! Shared RFC 4918 preconditions (`If-Match`, `If-None-Match`), write-lock checks,
//! container scratch RBAC, and lock serialization helpers for `/dav/vault/**`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Href, LockScope, LockToken, Precondition, Property,
};

use super::VaultContext;
pub(super) use super::guard_if::{evaluate_vault_if, resolve_vault_etag};
use crate::api::dav::{DavReject, dav_error_response, dav_precondition_response, reject};
use crate::api::etag::{if_match_is_any, if_match_matches, if_match_tags, if_none_match_matches};
use crate::app::dav_vault::lock_path::{LockPath, is_root_metadata};
use crate::app::dav_vault::tree::VaultContainerEntry;
use crate::app::dav_vault::{
    EtagMatchSpec, ScratchClass, ScratchError, VaultLock, WriteLockScope, classify_scratch,
};
use crate::permissions::ContainerPermission;

/// Whether a scratch request reads or mutates a path inside a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScratchAccess {
    Read,
    Write,
}

/// Existence and optional strong entity tag of a precondition target (distinguishing an
/// absent target from an existing collection without an `ETag` per RFC 9110 §13.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetState<'a> {
    /// No resource or collection currently exists at the target URI.
    Absent,
    /// Target exists as a collection (has no strong `ETag`).
    Collection,
    /// Target exists as a non-collection resource with an optional unquoted strong `ETag`.
    Resource(Option<&'a str>),
}

/// Whether `headers` contains an `ETag` precondition (`If-Match` or bracketed `If` entity tag).
#[must_use]
pub(super) fn has_etag_precondition(headers: &HeaderMap) -> bool {
    headers.contains_key(IF_MATCH) || has_bracketed_if_etag(headers)
}

/// Whether the `If` header carries any bracketed entity-tag assertion (`[...]`).
#[must_use]
pub(super) fn has_bracketed_if_etag(headers: &HeaderMap) -> bool {
    headers
        .get("if")
        .is_some_and(|raw| raw.as_bytes().contains(&b'['))
}

/// Whether `headers` needs the target resource's current strong `ETag` before mutating.
#[must_use]
pub(super) fn needs_target_etag(headers: &HeaderMap) -> bool {
    has_etag_precondition(headers) || headers.contains_key(IF_NONE_MATCH)
}

/// Classifies `segments` as a quarantined scratch path, while ensuring a real container
/// whose name looks like a scratch suffix (e.g. `Draft.tmp`) is NEVER misclassified as
/// a root-level scratch resource.
pub(super) async fn classify_vault_scratch(
    ctx: &VaultContext,
    segments: &[String],
) -> Result<Option<ScratchClass>, DavReject> {
    let Some(class) = classify_scratch(segments) else {
        return Ok(None);
    };
    if segments.len() == 1 && ctx.container_of(segments).await?.is_some() {
        return Ok(None);
    }
    Ok(Some(class))
}

/// Enforces container existence (`404` for missing/inaccessible/Diary containers) and,
/// on mutating methods, `ContainerPermission::ManageCards` (`403` for `Viewer`/`Commenter`)
/// whenever a scratch path sits inside a container (`segments.len() >= 2` and `segments[0]`
/// is not root-level dot metadata like `.obsidian` or `.remotely-save*`).
pub(super) async fn check_scratch_container_access(
    ctx: &VaultContext,
    segments: &[String],
    access: ScratchAccess,
) -> Result<Option<VaultContainerEntry>, DavReject> {
    if segments.len() < 2 || is_root_metadata(segments) {
        return Ok(None);
    }
    let entry = ctx
        .container_of(segments)
        .await?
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
    Ok(Some(entry))
}

/// Checks active write locks on `lock_path`, requiring the lock owner to match the
/// caller AND the token to be submitted in `submitted_tokens`, returning `423 Locked` otherwise.
pub(super) async fn check_vault_write_locks(
    ctx: &VaultContext,
    lock_path: &LockPath,
    scope: WriteLockScope,
    submitted_tokens: &[String],
) -> Result<(), DavReject> {
    if let Err((locked_path, locked_kind)) = ctx.vault.runtime().check_write_locks(
        ctx.key(&lock_path.key()),
        &ctx.vault.user_id,
        scope,
        submitted_tokens,
    ) {
        let href = ctx.lock_error_href(&locked_path, locked_kind).await?;
        return Err(reject(dav_precondition_response(
            StatusCode::LOCKED,
            &Precondition::LockTokenSubmitted(href),
        )));
    }
    Ok(())
}

/// Checks the write locks on, above and below each of `paths`: what a `DELETE` or `MOVE`
/// takes away or puts in place.
pub(super) async fn check_subtree_locks(
    ctx: &VaultContext,
    paths: impl IntoIterator<Item = &LockPath>,
    submitted_tokens: &[String],
) -> Result<(), DavReject> {
    for path in paths {
        let scope = WriteLockScope::SubtreeAndParent;
        check_vault_write_locks(ctx, path, scope, submitted_tokens).await?;
    }
    Ok(())
}

/// Enforces RFC 9110 `If-Match` and `If-None-Match` preconditions for write requests (`412`),
/// properly distinguishing absent targets from existing collections without strong `ETag`s.
pub(super) fn check_write_preconditions(
    headers: &HeaderMap,
    target: TargetState<'_>,
) -> Result<(), DavReject> {
    let exists = !matches!(target, TargetState::Absent);
    let current_quoted = match target {
        TargetState::Resource(Some(e)) => EntityTag::strong(e).ok().map(|t| t.to_string()),
        TargetState::Absent | TargetState::Collection | TargetState::Resource(None) => None,
    };
    if headers.contains_key(IF_MATCH) {
        // What has no tag to name is met by `*` alone, and what is not there by nothing.
        let named = current_quoted.as_deref().map_or_else(
            || if_match_is_any(headers),
            |tag| if_match_matches(headers, tag),
        );
        if !(exists && named) {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        }
    }
    if headers.contains_key(IF_NONE_MATCH) && exists {
        let blocked = header_has_wildcard(headers, IF_NONE_MATCH)
            || current_quoted
                .as_deref()
                .is_some_and(|quoted| if_none_match_matches(headers, quoted));
        if blocked {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        }
    }
    Ok(())
}

/// Parses an `If-Match` or `If-None-Match` header into an [`EtagMatchSpec`] for atomic
/// verification inside [`crate::app::dav_vault::VaultRuntime::put_scratch`].
///
/// `If-Match` is read by the reader [`check_write_preconditions`] asks: a request that
/// passed there is met here by the same tags, if what is there has not changed since.
/// `If-None-Match` is cut at its commas, line by line.
#[must_use]
pub(super) fn parse_etag_match_spec(
    headers: &HeaderMap,
    name: &HeaderName,
) -> Option<EtagMatchSpec> {
    if *name == IF_MATCH {
        return headers.contains_key(IF_MATCH).then(|| {
            if if_match_is_any(headers) {
                EtagMatchSpec::Any
            } else {
                EtagMatchSpec::Tags(if_match_tags(headers))
            }
        });
    }
    let mut vals = headers.get_all(name).iter();
    let first = vals.next()?;
    let mut tags = Vec::new();
    for val in std::iter::once(first).chain(vals) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed == "*" {
            return Some(EtagMatchSpec::Any);
        }
        tags.extend(
            trimmed
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
        );
    }
    Some(EtagMatchSpec::Tags(tags))
}

/// Whether any value of `header` is the RFC 9110 wildcard `*`.
#[must_use]
pub(super) fn header_has_wildcard(headers: &HeaderMap, name: HeaderName) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|raw| raw.trim() == "*")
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
/// collection lock roots, projecting `c:<container_id>` keys through the caller's `containers`.
pub(super) fn build_lock_parts(
    ctx: &VaultContext,
    containers: &HashMap<String, String>,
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
            let root = ctx
                .href_for_lock_key_with(&lock.path, lock.kind, containers)
                .ok()
                .flatten()?;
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
pub(super) async fn scratch_err_response(ctx: &VaultContext, err: ScratchError) -> Response {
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
        ScratchError::Forbidden => StatusCode::FORBIDDEN.into_response(),
        ScratchError::Locked { path, kind } => match ctx.lock_error_href(&path, kind).await {
            Ok(href) => dav_precondition_response(
                StatusCode::LOCKED,
                &Precondition::LockTokenSubmitted(href),
            ),
            Err(resp) => resp.into_response(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::etag::{IF_MATCH_FIELDS, if_match_headers};

    /// The status a write with `headers` is refused with, of what `target` is.
    fn refused(headers: &HeaderMap, target: TargetState<'_>) -> Option<StatusCode> {
        let refusal = check_write_preconditions(headers, target).err()?;
        Some(refusal.into_response().status())
    }

    #[test]
    fn if_match_of_a_write_is_met_by_the_tag_in_a_well_made_list() {
        const FAILED: Option<StatusCode> = Some(StatusCode::PRECONDITION_FAILED);
        let file = TargetState::Resource(Some("abc123"));
        assert_eq!(refused(&HeaderMap::new(), file), None, "no field");
        for (field, names) in IF_MATCH_FIELDS {
            let asked = if_match_headers(field, "\"abc123\"");
            let met = if names { None } else { FAILED };
            assert_eq!(refused(&asked, file), met, "{field:?}");
            assert_eq!(refused(&asked, TargetState::Absent), FAILED, "{field:?}");
            // What has no tag to name is met by a star and nothing else.
            let star = if field.trim() == "*" { None } else { FAILED };
            for untagged in [TargetState::Collection, TargetState::Resource(None)] {
                assert_eq!(refused(&asked, untagged), star, "{untagged:?} {field:?}");
            }
        }
    }

    /// The scratch transfer compares the spec again under its lock. A write that passed
    /// the check before its body was read is not refused there while the file is the same.
    #[test]
    fn if_match_spec_of_a_scratch_write_is_met_where_the_check_before_it_is() {
        let tag = "\"abc123\"".to_owned();
        assert_eq!(parse_etag_match_spec(&HeaderMap::new(), &IF_MATCH), None);
        for (field, names) in IF_MATCH_FIELDS {
            let asked = if_match_headers(field, &tag);
            let met = match parse_etag_match_spec(&asked, &IF_MATCH) {
                Some(EtagMatchSpec::Any) => true,
                Some(EtagMatchSpec::Tags(tags)) => tags.contains(&tag),
                None => false,
            };
            assert_eq!(met, names, "{field:?}");
        }
    }
}
