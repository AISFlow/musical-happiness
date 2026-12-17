//! Bounded TTL principal-private in-memory quarantine for OS/client metadata
//! (`.DS_Store`, `._*`, `.obsidian/**`, `.remotely-save*`) and editor atomic-save
//! scratch files (`*.tmp`, `*.swp`, `.~*`) inside `/dav/vault/**`.
//!
//! Every entry is keyed by `(org_id, workspace_id, user_id, path)` and bounded by
//! per-user, per-org, and global ceilings so one principal or tenant can never read,
//! overwrite, delete, or evict another's scratch buffers.

use std::path::Path;
use std::time::{Duration, Instant};

use fvoci_model::BODY_MAX_BYTES;
use fvoci_webdav::Overwrite;

use super::locks_scratch::{ScratchKey, ScratchPathKey, VaultRuntime, VaultState};
use super::sha256_hex;

/// Limits for principal-private scratch quarantine: global, per-org, per-user, and depth.
const GLOBAL_ENTRIES: usize = 1_024;
const ORG_ENTRIES: usize = 256;
const USER_ENTRIES: usize = 64;
const GLOBAL_BYTES: usize = 32 * 1024 * 1024;
const ORG_BYTES: usize = 16 * 1024 * 1024;
const USER_BYTES: usize = BODY_MAX_BYTES;
const MAX_DEPTH: usize = 16;

/// Maximum size of one OS/client metadata file (`.DS_Store`, `._*`, `.obsidian/**`, etc.).
pub(crate) const MAX_METADATA_SCRATCH_BYTES: usize = 64 * 1024;
/// Maximum size of one atomic-save temp file (`*.tmp`, `*.swp`, `.~*`).
pub(crate) const MAX_ATOMIC_TEMP_BYTES: usize = BODY_MAX_BYTES;
/// In-memory TTL for quarantined metadata and atomic-save temp files (15 min).
const SCRATCH_TTL: Duration = Duration::from_mins(15);

/// Classification of a quarantined scratch path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScratchClass {
    /// OS / sync client metadata (`.DS_Store`, `._*`, `.obsidian/**`, `.remotely-save*`).
    Metadata,
    /// Editor atomic-save temp / swap files (`*.tmp`, `*.swp`, `.~*`).
    AtomicTemp,
}

impl ScratchClass {
    /// Maximum permitted payload size in bytes for this scratch class.
    #[must_use]
    pub(crate) const fn max_bytes(self) -> usize {
        match self {
            Self::Metadata => MAX_METADATA_SCRATCH_BYTES,
            Self::AtomicTemp => MAX_ATOMIC_TEMP_BYTES,
        }
    }
}

/// Classifies whether `segments` belong to OS/client metadata or atomic-save scratch files.
#[must_use]
pub(crate) fn classify_scratch(segments: &[String]) -> Option<ScratchClass> {
    let last = segments.last()?;
    for seg in segments {
        let lower = seg.to_ascii_lowercase();
        if lower == ".obsidian" || lower.starts_with(".remotely-save") {
            return Some(ScratchClass::Metadata);
        }
    }
    let last_lower = last.to_ascii_lowercase();
    if matches!(
        last_lower.as_str(),
        ".ds_store" | "thumbs.db" | "desktop.ini" | ".localized"
    ) || last.starts_with("._")
    {
        return Some(ScratchClass::Metadata);
    }
    let has_temp_ext = Path::new(last)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "tmp" | "swp" | "swo" | "part" | "partial"
            )
        });
    if last.starts_with(".~") || last.starts_with(".#") || has_temp_ext || last_lower.ends_with('~')
    {
        return Some(ScratchClass::AtomicTemp);
    }
    None
}

/// Payload of a quarantined scratch entry.
#[derive(Debug, Clone)]
pub(crate) enum ScratchKind {
    /// Virtual scratch directory (e.g. `.obsidian/`).
    Collection,
    /// Quarantined scratch file payload (always served as `application/octet-stream`).
    Resource { bytes: Vec<u8>, etag: String },
}

/// One quarantined metadata or atomic-save entry.
#[derive(Debug, Clone)]
pub(crate) struct ScratchEntry {
    pub(crate) kind: ScratchKind,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
    expires_at: Instant,
}

impl ScratchEntry {
    fn collection(now_ms: i64, now: Instant) -> Self {
        Self {
            kind: ScratchKind::Collection,
            created_at: now_ms,
            updated_at: now_ms,
            expires_at: now + SCRATCH_TTL,
        }
    }

    fn byte_len(&self) -> usize {
        match &self.kind {
            ScratchKind::Collection => 0,
            ScratchKind::Resource { bytes, .. } => bytes.len(),
        }
    }
}

/// Why a scratch mutation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScratchError {
    /// Entry exceeds its class payload ceiling (`413`).
    TooLarge,
    /// Per-user, per-org, or global scratch entry/byte/depth cap reached (`507`).
    StorageFull,
    /// Target already exists on `MKCOL`, `PUT` targets a collection, or ancestor is a file (`405`).
    AlreadyExistsOrCollection,
    /// Destination exists and `Overwrite: F` (`412`).
    PreconditionFailed,
    /// Source scratch entry not found (`404`).
    NotFound,
}

impl VaultRuntime {
    /// Reads one principal-private quarantined scratch entry if present and unexpired.
    #[must_use]
    pub(crate) fn get_scratch(&self, key: ScratchKey<'_>) -> Option<ScratchEntry> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        state.scratch.get(&key.owned()).cloned()
    }

    /// Lists direct unexpired principal-private scratch children under `parent`.
    #[must_use]
    pub(crate) fn list_scratch_children(
        &self,
        parent: ScratchKey<'_>,
    ) -> Vec<(String, ScratchEntry)> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let mut out = Vec::new();
        for (entry_key, entry) in &state.scratch {
            if !same_owner(entry_key, parent) {
                continue;
            }
            if let Some(child_name) = direct_child_name(parent.path, &entry_key.path) {
                out.push((child_name.to_owned(), entry.clone()));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Creates a quarantined scratch collection (e.g. `.obsidian/`).
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::AlreadyExistsOrCollection`] or [`ScratchError::StorageFull`].
    pub(crate) fn mkcol_scratch(
        &self,
        key: ScratchKey<'_>,
        now_ms: i64,
    ) -> Result<(), ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let owned = key.owned();
        if state.scratch.contains_key(&owned) {
            return Err(ScratchError::AlreadyExistsOrCollection);
        }
        let ancestors = collect_missing_scratch_ancestors(&state, key)?;
        check_scratch_capacity(&state, key, ancestors.len() + 1, 0, 0)?;
        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        state
            .scratch
            .insert(owned, ScratchEntry::collection(now_ms, now));
        Ok(())
    }

    /// Stores a principal-private metadata or atomic-save file, auto-creating intermediate
    /// scratch collections (such as `.obsidian/`) only after validating depth and caps.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::TooLarge`], [`ScratchError::StorageFull`], or
    /// [`ScratchError::AlreadyExistsOrCollection`].
    pub(crate) fn put_scratch(
        &self,
        key: ScratchKey<'_>,
        class: ScratchClass,
        bytes: Vec<u8>,
        now_ms: i64,
    ) -> Result<(bool, String), ScratchError> {
        if bytes.len() > class.max_bytes() || bytes.len() > USER_BYTES {
            return Err(ScratchError::TooLarge);
        }
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let owned = key.owned();
        if let Some(existing) = state.scratch.get(&owned)
            && matches!(existing.kind, ScratchKind::Collection)
        {
            return Err(ScratchError::AlreadyExistsOrCollection);
        }
        let ancestors = collect_missing_scratch_ancestors(&state, key)?;
        let prev_bytes = state.scratch.get(&owned).map_or(0, ScratchEntry::byte_len);
        let replacing = usize::from(state.scratch.contains_key(&owned));
        let added_entries = ancestors.len() + 1 - replacing;
        check_scratch_capacity(&state, key, added_entries, prev_bytes, bytes.len())?;

        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        let created = if let Some(prev) = state.scratch.remove(&owned) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
            false
        } else {
            true
        };
        let etag = sha256_hex(&bytes);
        state.scratch_bytes = state.scratch_bytes.saturating_add(bytes.len());
        state.scratch.insert(
            owned,
            ScratchEntry {
                kind: ScratchKind::Resource {
                    bytes,
                    etag: etag.clone(),
                },
                created_at: now_ms,
                updated_at: now_ms,
                expires_at: now + SCRATCH_TTL,
            },
        );
        Ok((created, etag))
    }

    /// Deletes a principal-private quarantined scratch entry (and descendants if a collection).
    pub(crate) fn delete_scratch(&self, key: ScratchKey<'_>) -> bool {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let prefix = format!("{}/", key.path);
        let keys: Vec<ScratchPathKey> = state
            .scratch
            .keys()
            .filter(|k| same_owner(k, key) && (k.path == key.path || k.path.starts_with(&prefix)))
            .cloned()
            .collect();
        if keys.is_empty() {
            return false;
        }
        for k in keys {
            if let Some(removed) = state.scratch.remove(&k) {
                state.scratch_bytes = state.scratch_bytes.saturating_sub(removed.byte_len());
            }
        }
        true
    }

    /// Moves a scratch resource to another scratch path for the same principal.
    /// Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError`] if missing, overwrite is forbidden, ancestor is a file, or full.
    pub(crate) fn move_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        self.transfer_scratch(src, dst_path, overwrite, now_ms, ScratchTransfer::Move)
    }

    /// Copies a scratch resource to another scratch path for the same principal.
    /// Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError`] if missing, overwrite is forbidden, too large, or full.
    pub(crate) fn copy_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        self.transfer_scratch(src, dst_path, overwrite, now_ms, ScratchTransfer::Copy)
    }

    fn transfer_scratch(
        &self,
        src: ScratchKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        now_ms: i64,
        mode: ScratchTransfer,
    ) -> Result<bool, ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let src_key = src.owned();
        let dst = ScratchKey::new(src.org_id, src.workspace_id, src.user_id, dst_path);
        let dst_key = dst.owned();
        if !state.scratch.contains_key(&src_key) {
            return Err(ScratchError::NotFound);
        }
        let exists = state.scratch.contains_key(&dst_key);
        if exists && overwrite != Overwrite::Allowed {
            return Err(ScratchError::PreconditionFailed);
        }
        if src_key == dst_key {
            if let Some(entry) = state.scratch.get_mut(&src_key) {
                entry.updated_at = now_ms;
                entry.expires_at = now + SCRATCH_TTL;
            }
            return Ok(false);
        }
        let ancestors = collect_missing_scratch_ancestors(&state, dst)?;
        let prev_bytes = state
            .scratch
            .get(&dst_key)
            .map_or(0, ScratchEntry::byte_len);
        let src_len = state.scratch[&src_key].byte_len();
        let (added_entries, replaced_bytes, incoming_bytes) = match mode {
            ScratchTransfer::Move => (ancestors.len().saturating_sub(usize::from(exists)), 0, 0),
            ScratchTransfer::Copy => {
                if src_len > USER_BYTES {
                    return Err(ScratchError::TooLarge);
                }
                (
                    ancestors.len() + 1 - usize::from(exists),
                    prev_bytes,
                    src_len,
                )
            }
        };
        check_scratch_capacity(&state, dst, added_entries, replaced_bytes, incoming_bytes)?;
        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        if let Some(prev) = state.scratch.remove(&dst_key) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
        }
        let mut entry = match mode {
            ScratchTransfer::Move => state.scratch.remove(&src_key).expect("checked above"),
            ScratchTransfer::Copy => {
                state.scratch_bytes = state.scratch_bytes.saturating_add(src_len);
                state.scratch[&src_key].clone()
            }
        };
        entry.updated_at = now_ms;
        entry.expires_at = now + SCRATCH_TTL;
        state.scratch.insert(dst_key, entry);
        Ok(!exists)
    }
}

#[derive(Clone, Copy)]
enum ScratchTransfer {
    Move,
    Copy,
}

fn sweep_scratch(state: &mut VaultState, now: Instant) {
    let mut removed_bytes = 0_usize;
    state.scratch.retain(|_, entry| {
        let keep = entry.expires_at > now;
        if !keep {
            removed_bytes = removed_bytes.saturating_add(entry.byte_len());
        }
        keep
    });
    state.scratch_bytes = state.scratch_bytes.saturating_sub(removed_bytes);
}

fn check_scratch_capacity(
    state: &VaultState,
    key: ScratchKey<'_>,
    added_entries: usize,
    replaced_bytes: usize,
    incoming_bytes: usize,
) -> Result<(), ScratchError> {
    let (mut org_entries, mut org_bytes) = (0_usize, 0_usize);
    let (mut user_entries, mut user_bytes) = (0_usize, 0_usize);
    for (k, entry) in &state.scratch {
        if k.org_id != key.org_id {
            continue;
        }
        let len = entry.byte_len();
        org_entries += 1;
        org_bytes = org_bytes.saturating_add(len);
        if k.user_id == key.user_id {
            user_entries += 1;
            user_bytes = user_bytes.saturating_add(len);
        }
    }
    let fits = |n: usize, b: usize, max_n: usize, max_b: usize| {
        n.saturating_add(added_entries) <= max_n
            && b.saturating_sub(replaced_bytes)
                .saturating_add(incoming_bytes)
                <= max_b
    };
    let ok = fits(user_entries, user_bytes, USER_ENTRIES, USER_BYTES)
        && fits(org_entries, org_bytes, ORG_ENTRIES, ORG_BYTES)
        && fits(
            state.scratch.len(),
            state.scratch_bytes,
            GLOBAL_ENTRIES,
            GLOBAL_BYTES,
        );
    if !ok {
        return Err(ScratchError::StorageFull);
    }
    Ok(())
}

fn same_owner(a: &ScratchPathKey, b: ScratchKey<'_>) -> bool {
    a.org_id == b.org_id && a.workspace_id == b.workspace_id && a.user_id == b.user_id
}

fn collect_missing_scratch_ancestors(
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

fn insert_scratch_ancestors(
    state: &mut VaultState,
    ancestors: Vec<ScratchPathKey>,
    now_ms: i64,
    now: Instant,
) {
    for anc in ancestors {
        state
            .scratch
            .insert(anc, ScratchEntry::collection(now_ms, now));
    }
}

fn direct_child_name<'a>(parent: &str, candidate: &'a str) -> Option<&'a str> {
    if candidate.is_empty() {
        return None;
    }
    let rest = if parent.is_empty() {
        candidate
    } else {
        candidate.strip_prefix(parent)?.strip_prefix('/')?
    };
    (!rest.is_empty() && !rest.contains('/')).then_some(rest)
}
