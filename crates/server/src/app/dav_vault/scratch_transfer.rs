//! Recursive `MOVE` and `COPY` operations for principal-private scratch entries and
//! scratch collections inside `/dav/vault/**`.

use std::time::Instant;

use fvoci_webdav::Overwrite;

use super::locks_scratch::{ScratchKey, ScratchPathKey, VaultRuntime, VaultState};
use super::scratch::{
    EtagMatchSpec, ExpectedGeneration, MAX_DEPTH, SCRATCH_TTL, ScratchDelta, ScratchEntry,
    ScratchError, ScratchKind, ScratchPutGuard, USER_BYTES, check_scratch_capacity,
    classify_scratch, same_owner, sweep_scratch,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScratchTransfer {
    Move,
    Copy,
}

impl VaultRuntime {
    /// Moves a scratch resource or collection (recursively with all descendants) to another
    /// scratch path for the same principal. Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError`] if missing, overwrite is forbidden, moving into self or own
    /// descendant, source generation changed, ancestor is a file, or full.
    pub(crate) fn move_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        expected_src_generation: Option<u64>,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        self.transfer_scratch(
            src,
            dst_path,
            overwrite,
            expected_src_generation,
            now_ms,
            ScratchTransfer::Move,
        )
    }

    /// Copies a scratch resource or collection (recursively with all descendants) to another
    /// scratch path for the same principal. Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError`] if missing, overwrite is forbidden, copying into own
    /// descendant, source generation changed, too large, or full.
    pub(crate) fn copy_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        expected_src_generation: Option<u64>,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        self.transfer_scratch(
            src,
            dst_path,
            overwrite,
            expected_src_generation,
            now_ms,
            ScratchTransfer::Copy,
        )
    }

    fn transfer_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        expected_src_generation: Option<u64>,
        now_ms: i64,
        mode: ScratchTransfer,
    ) -> Result<bool, ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let src_key = src.owned();
        let dst = ScratchKey::new(src.org_id, src.workspace_id, src.user_id, dst_path);
        let dst_key = dst.owned();
        let Some(root_entry) = state.scratch.get(&src_key) else {
            return Err(ScratchError::NotFound);
        };
        if let Some(expected) = expected_src_generation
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
        if exists && overwrite != Overwrite::Allowed {
            return Err(ScratchError::PreconditionFailed);
        }
        let ancestors = collect_missing_scratch_ancestors(&state, dst)?;
        let (mapped, src_bytes) = plan_mapped_subtree(&state.scratch, src, &src_prefix, dst_path)?;
        let dst_overwritten = collect_subtree(&state.scratch, dst, &dst_prefix);
        let delta = compute_transfer_delta(
            mode,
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
        apply_subtree_transfer(&mut state, mapped, mode, now_ms, now);
        Ok(!exists)
    }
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
    mode: ScratchTransfer,
    ancestor_count: usize,
    src_count: usize,
    src_bytes: usize,
    dst_overwritten: &[(ScratchPathKey, usize)],
) -> Result<ScratchDelta, ScratchError> {
    let removed_entries = dst_overwritten.len();
    let removed_bytes: usize = dst_overwritten.iter().map(|(_, b)| *b).sum();
    match mode {
        ScratchTransfer::Move => Ok(ScratchDelta {
            added_entries: ancestor_count,
            removed_entries,
            removed_bytes,
            incoming_bytes: 0,
        }),
        ScratchTransfer::Copy => {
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
    state: &mut super::locks_scratch::VaultState,
    mapped: Vec<(ScratchPathKey, ScratchPathKey)>,
    mode: ScratchTransfer,
    now_ms: i64,
    now: Instant,
) {
    let mut staged: Vec<(ScratchPathKey, ScratchEntry)> = Vec::with_capacity(mapped.len());
    for (src_k, dst_k) in mapped {
        let mut entry = match mode {
            ScratchTransfer::Move => state.scratch.remove(&src_k).expect("checked above"),
            ScratchTransfer::Copy => {
                let cloned = state.scratch[&src_k].clone();
                state.scratch_bytes = state.scratch_bytes.saturating_add(cloned.byte_len());
                cloned
            }
        };
        if mode == ScratchTransfer::Copy {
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
