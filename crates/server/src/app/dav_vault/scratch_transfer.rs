//! Recursive `MOVE` and `COPY` operations for principal-private scratch entries and
//! scratch collections inside `/dav/vault/**`.

use std::time::Instant;

use fvoci_webdav::Overwrite;

use super::locks_scratch::{
    ScratchKey, ScratchPathKey, VaultKey, VaultRuntime, VaultState, WriteLockScope,
    check_write_locks_in_state, sweep_locks,
};
use super::scratch::{
    EtagMatchSpec, ExpectedGeneration, MAX_DEPTH, SCRATCH_TTL, ScratchDelta, ScratchEntry,
    ScratchError, ScratchKind, ScratchPutGuard, USER_BYTES, check_scratch_capacity,
    classify_scratch, same_owner, sweep_scratch,
};

/// Whether a transfer copies (`Copy`) or moves (`Move`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferKind {
    Copy,
    Move,
}

/// How a scratch entry is copied or moved, and what the request is held to until the
/// moment it is carried out: its write locks may have been taken by another since the
/// handler looked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScratchTransfer<'a> {
    pub(crate) kind: TransferKind,
    pub(crate) overwrite: Overwrite,
    /// The generation of the source the request's `ETag` precondition was held against.
    pub(crate) expected_src_generation: Option<u64>,
    /// The key the locks of the source are kept under (not its scratch path).
    pub(crate) src_lock_path: &'a str,
    /// The key the locks of the destination are kept under.
    pub(crate) dst_lock_path: &'a str,
    pub(crate) submitted_tokens: &'a [String],
}

impl VaultRuntime {
    /// Checks the write locks of `transfer` from the scratch entry `src`, for one whose
    /// destination is a live note or attachment: that is written past the mutex, so this
    /// comes right before the write.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::Locked`] for the first lock in the way.
    pub(crate) fn check_transfer_locks(
        &self,
        src: ScratchKey<'_>,
        transfer: &ScratchTransfer<'_>,
    ) -> Result<(), ScratchError> {
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, Instant::now());
        check_transfer_locks_in_state(&state, src, transfer)
    }

    /// Moves or copies a scratch resource or collection (recursively with all descendants)
    /// to another scratch path for the same principal. Returns `true` if destination was
    /// created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError`] if missing, locked, overwrite is forbidden, transferring
    /// into itself or its own descendant, source generation changed, ancestor is a file,
    /// too large, or full.
    pub(crate) fn transfer_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        transfer: &ScratchTransfer<'_>,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        sweep_scratch(&mut state, now);
        let src_key = src.owned();
        let dst = ScratchKey::new(src.org_id, src.workspace_id, src.user_id, dst_path);
        let dst_key = dst.owned();
        let Some(root_entry) = state.scratch.get(&src_key) else {
            return Err(ScratchError::NotFound);
        };
        check_transfer_locks_in_state(&state, src, transfer)?;
        if let Some(expected) = transfer.expected_src_generation
            && root_entry.generation != expected
        {
            return Err(ScratchError::PreconditionFailed);
        }
        let src_prefix = format!("{}/", src.path);
        let dst_prefix = format!("{dst_path}/");
        if src.path == dst_path
            || dst_path.starts_with(&src_prefix)
            || src.path.starts_with(&dst_prefix)
        {
            return Err(ScratchError::Forbidden);
        }
        let exists = state.scratch.contains_key(&dst_key);
        if exists && transfer.overwrite != Overwrite::Allowed {
            return Err(ScratchError::PreconditionFailed);
        }
        let ancestors = collect_missing_scratch_ancestors(&state, dst)?;
        let (mapped, src_bytes) = plan_mapped_subtree(&state.scratch, src, &src_prefix, dst_path)?;
        let dst_overwritten = collect_subtree(&state.scratch, dst, &dst_prefix);
        let delta = compute_transfer_delta(
            transfer.kind,
            ancestors.len(),
            mapped.len(),
            src_bytes,
            &dst_overwritten,
        )?;
        check_scratch_capacity(&state, dst, delta)?;

        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        for (old_dst, _) in dst_overwritten {
            if let Some(removed) = state.scratch.remove(&old_dst) {
                state.scratch_bytes = state.scratch_bytes.saturating_sub(removed.byte_len());
            }
        }
        apply_subtree_transfer(&mut state, mapped, transfer.kind, now_ms, now);
        Ok(!exists)
    }
}

/// A `MOVE` takes the source away and both write the destination, each with what is below
/// it and as a member of its parent; a `COPY` leaves the source as it is.
fn check_transfer_locks_in_state(
    state: &VaultState,
    src: ScratchKey<'_>,
    transfer: &ScratchTransfer<'_>,
) -> Result<(), ScratchError> {
    let taken = (transfer.kind == TransferKind::Move).then_some(transfer.src_lock_path);
    for path in taken.into_iter().chain([transfer.dst_lock_path]) {
        check_write_locks_in_state(
            &state.locks,
            VaultKey::new(src.org_id, src.workspace_id, path),
            src.user_id,
            WriteLockScope::SubtreeAndParent,
            transfer.submitted_tokens,
        )
        .map_err(|(path, kind)| ScratchError::Locked { path, kind })?;
    }
    Ok(())
}

fn plan_mapped_subtree(
    scratch: &std::collections::HashMap<ScratchPathKey, ScratchEntry>,
    src: ScratchKey<'_>,
    src_prefix: &str,
    dst_path: &str,
) -> Result<(Vec<(ScratchPathKey, ScratchPathKey)>, usize), ScratchError> {
    let src_subtree = collect_subtree(scratch, src, src_prefix);
    let src_bytes: usize = src_subtree.iter().map(|(_, b)| *b).sum();
    let mut mapped = Vec::with_capacity(src_subtree.len());
    for (k, _) in src_subtree {
        let mapped_path = remap_path(&k.path, src.path, src_prefix, dst_path);
        if mapped_path.split('/').filter(|s| !s.is_empty()).count() > MAX_DEPTH {
            return Err(ScratchError::StorageFull);
        }
        let target_key =
            ScratchKey::new(src.org_id, src.workspace_id, src.user_id, &mapped_path).owned();
        mapped.push((k, target_key));
    }
    Ok((mapped, src_bytes))
}

fn compute_transfer_delta(
    kind: TransferKind,
    ancestor_count: usize,
    src_count: usize,
    src_bytes: usize,
    dst_overwritten: &[(ScratchPathKey, usize)],
) -> Result<ScratchDelta, ScratchError> {
    let removed_entries = dst_overwritten.len();
    let removed_bytes: usize = dst_overwritten.iter().map(|(_, b)| *b).sum();
    match kind {
        TransferKind::Move => Ok(ScratchDelta {
            added_entries: ancestor_count,
            removed_entries,
            removed_bytes,
            incoming_bytes: 0,
        }),
        TransferKind::Copy => {
            if src_bytes > USER_BYTES {
                return Err(ScratchError::TooLarge);
            }
            Ok(ScratchDelta {
                added_entries: ancestor_count.saturating_add(src_count),
                removed_entries,
                removed_bytes,
                incoming_bytes: src_bytes,
            })
        }
    }
}

pub(super) fn collect_missing_scratch_ancestors(
    state: &VaultState,
    key: ScratchKey<'_>,
) -> Result<Vec<ScratchPathKey>, ScratchError> {
    let parts: Vec<&str> = key.path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() > MAX_DEPTH {
        return Err(ScratchError::StorageFull);
    }
    if parts.len() <= 1 {
        return Ok(Vec::new());
    }
    let mut missing = Vec::new();
    let mut prefix = String::new();
    for seg in &parts[..parts.len() - 1] {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(seg);
        let segs: Vec<String> = prefix.split('/').map(str::to_owned).collect();
        if classify_scratch(&segs).is_none() {
            continue;
        }
        let anc = ScratchKey::new(key.org_id, key.workspace_id, key.user_id, &prefix).owned();
        if let Some(existing) = state.scratch.get(&anc) {
            if !matches!(existing.kind, ScratchKind::Collection) {
                return Err(ScratchError::AlreadyExistsOrCollection);
            }
        } else {
            missing.push(anc);
        }
    }
    Ok(missing)
}

pub(super) fn insert_scratch_ancestors(
    state: &mut VaultState,
    ancestors: Vec<ScratchPathKey>,
    now_ms: i64,
    now: Instant,
) {
    for anc in ancestors {
        let generation = state.next_generation();
        state
            .scratch
            .insert(anc, ScratchEntry::collection(now_ms, now, generation));
    }
}

fn collect_subtree(
    scratch: &std::collections::HashMap<ScratchPathKey, ScratchEntry>,
    root: ScratchKey<'_>,
    prefix: &str,
) -> Vec<(ScratchPathKey, usize)> {
    scratch
        .iter()
        .filter(|(k, _)| same_owner(k, root) && (k.path == root.path || k.path.starts_with(prefix)))
        .map(|(k, e)| (k.clone(), e.byte_len()))
        .collect()
}

fn remap_path(path: &str, src_root: &str, src_prefix: &str, dst_root: &str) -> String {
    if path == src_root {
        dst_root.to_owned()
    } else if let Some(rest) = path.strip_prefix(src_prefix) {
        format!("{dst_root}/{rest}")
    } else {
        dst_root.to_owned()
    }
}

fn apply_subtree_transfer(
    state: &mut VaultState,
    mapped: Vec<(ScratchPathKey, ScratchPathKey)>,
    kind: TransferKind,
    now_ms: i64,
    now: Instant,
) {
    let mut staged: Vec<(ScratchPathKey, ScratchEntry)> = Vec::with_capacity(mapped.len());
    for (src_k, dst_k) in mapped {
        let mut entry = match kind {
            TransferKind::Move => state.scratch.remove(&src_k).expect("checked above"),
            TransferKind::Copy => {
                let cloned = state.scratch[&src_k].clone();
                state.scratch_bytes = state.scratch_bytes.saturating_add(cloned.byte_len());
                cloned
            }
        };
        if kind == TransferKind::Copy {
            entry.created_at = now_ms;
        }
        entry.updated_at = now_ms;
        entry.expires_at = now + SCRATCH_TTL;
        entry.generation = state.next_generation();
        staged.push((dst_k, entry));
    }
    for (dst_k, entry) in staged {
        state.scratch.insert(dst_k, entry);
    }
}

pub(super) fn verify_scratch_preconditions(
    existing: Option<&ScratchEntry>,
    guard: &ScratchPutGuard<'_>,
) -> Result<(), ScratchError> {
    let live_quoted = existing.and_then(|e| match &e.kind {
        ScratchKind::Resource { etag, .. } => Some(format!("\"{etag}\"")),
        ScratchKind::Collection => None,
    });
    if let Some(spec) = &guard.if_match {
        let matched = match spec {
            EtagMatchSpec::Any => existing.is_some(),
            EtagMatchSpec::Tags(tags) => live_quoted
                .as_deref()
                .is_some_and(|q| tags.iter().any(|t| t == q)),
        };
        if !matched {
            return Err(ScratchError::PreconditionFailed);
        }
    }
    if let Some(spec) = &guard.if_none_match {
        let blocked = match spec {
            EtagMatchSpec::Any => existing.is_some(),
            EtagMatchSpec::Tags(tags) => live_quoted
                .as_deref()
                .is_some_and(|q| tags.iter().any(|t| t == q)),
        };
        if blocked {
            return Err(ScratchError::PreconditionFailed);
        }
    }
    match guard.expected_generation {
        ExpectedGeneration::Absent if existing.is_some() => {
            return Err(ScratchError::PreconditionFailed);
        }
        ExpectedGeneration::Generation(expected)
            if existing.is_none_or(|e| e.generation != expected) =>
        {
            return Err(ScratchError::PreconditionFailed);
        }
        ExpectedGeneration::Any
        | ExpectedGeneration::Absent
        | ExpectedGeneration::Generation(_) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fvoci_model::dav::DavNodeKind;
    use fvoci_webdav::Depth;

    use super::super::locks_scratch::{LockSpec, LockVisibility, VaultLock};
    use super::super::scratch::ScratchClass;
    use super::*;

    const SRC: ScratchKey<'static> = ScratchKey::new("org", "ws", "alice", "Wiki/.a.md.tmp");
    const SRC_LOCK: &str = "c:w1/.a.md.tmp";
    const DST: &str = "Wiki/.b.md.tmp";
    const DST_LOCK: &str = "c:w1/.b.md.tmp";

    fn with_source() -> VaultRuntime {
        let rt = VaultRuntime::default();
        let guard = ScratchPutGuard::default();
        rt.put_scratch(SRC, ScratchClass::AtomicTemp, b"a".to_vec(), 1, &guard)
            .expect("the source is written");
        rt
    }

    fn lock(rt: &VaultRuntime, path: &str, owner_user_id: &str, depth: Depth) -> VaultLock {
        let spec = LockSpec {
            owner_user_id,
            kind: DavNodeKind::Resource,
            visibility: LockVisibility::Shared,
            depth,
            owner_xml: None,
            ttl: Duration::from_mins(1),
        };
        rt.acquire_lock(VaultKey::new("org", "ws", path), spec)
            .expect("the lock is free")
    }

    fn transfer(kind: TransferKind, submitted_tokens: &[String]) -> ScratchTransfer<'_> {
        ScratchTransfer {
            kind,
            overwrite: Overwrite::Allowed,
            expected_src_generation: None,
            src_lock_path: SRC_LOCK,
            dst_lock_path: DST_LOCK,
            submitted_tokens,
        }
    }

    /// The handler looks at the locks and carries the transfer out later: whatever it saw,
    /// a lock that is there by then is in the way.
    #[test]
    fn a_transfer_is_refused_by_a_lock_taken_since_the_request_was_checked() {
        for (locked, depth, refuses_copy) in [
            (DST_LOCK, Depth::Zero, true),
            ("c:w1", Depth::Infinity, true),
            // Both ends are members of the locked collection, which the transfer changes.
            ("c:w1", Depth::Zero, true),
            // A copy leaves its source as it is.
            (SRC_LOCK, Depth::Zero, false),
        ] {
            let rt = with_source();
            for kind in [TransferKind::Move, TransferKind::Copy] {
                let request = transfer(kind, &[]);
                assert_eq!(rt.check_transfer_locks(SRC, &request), Ok(()), "{kind:?}");
            }
            let bobs = lock(&rt, locked, "bob", depth);
            let refusal = ScratchError::Locked {
                path: locked.to_owned(),
                kind: DavNodeKind::Resource,
            };
            for kind in [TransferKind::Move, TransferKind::Copy] {
                // Another's token, seen in a `PROPFIND`, opens nothing.
                let request = transfer(kind, std::slice::from_ref(&bobs.token));
                let refused = kind == TransferKind::Move || refuses_copy;
                let done = rt.transfer_scratch(SRC, DST, &request, 2);
                if refused {
                    assert_eq!(done.as_ref(), Err(&refusal), "{kind:?} past {locked}");
                    let checked = rt.check_transfer_locks(SRC, &request);
                    assert_eq!(checked.as_ref(), Err(&refusal), "{kind:?} past {locked}");
                    assert!(rt.get_scratch(SRC).is_some(), "the source is kept");
                } else {
                    assert_eq!(done, Ok(true), "{kind:?} past {locked}");
                }
            }
        }
    }

    #[test]
    fn a_transfer_that_submits_the_tokens_of_its_own_locks_is_carried_out() {
        let rt = with_source();
        let tokens = [SRC_LOCK, DST_LOCK].map(|path| lock(&rt, path, "alice", Depth::Zero).token);
        let one = transfer(TransferKind::Move, &tokens[..1]);
        assert!(
            matches!(
                rt.transfer_scratch(SRC, DST, &one, 2),
                Err(ScratchError::Locked { path, .. }) if path == DST_LOCK
            ),
            "the destination's token is missing"
        );
        let both = transfer(TransferKind::Move, &tokens);
        assert_eq!(rt.transfer_scratch(SRC, DST, &both, 2), Ok(true));
        assert!(rt.get_scratch(SRC).is_none(), "moved");
    }
}
