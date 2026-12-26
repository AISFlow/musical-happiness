//! Bounded TTL principal-private in-memory quarantine for OS/client metadata
//! (`.DS_Store`, `._*`, `.obsidian/**`, `.remotely-save*`) and editor atomic-save
//! scratch files (`*.tmp`, `*.swp`, `.~*`) inside `/dav/vault/**`.
//!
//! Every entry is keyed by `(org_id, workspace_id, user_id, path)` and bounded by
//! global per-user, per-org, and global ceilings so one principal or tenant can never read,
//! overwrite, delete, or evict another's scratch buffers.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_model::BODY_MAX_BYTES;
use fvoci_model::dav::DavNodeKind;

use super::locks_scratch::{
    ScratchKey, ScratchPathKey, VaultKey, VaultRuntime, VaultState, WriteLockScope,
    check_write_locks_in_state, sweep_locks,
};
use super::scratch_transfer::{
    ScratchTransfer, collect_missing_scratch_ancestors, insert_scratch_ancestors,
};
use super::sha256_hex;

/// Limits for principal-private scratch quarantine: global, per-org, per-user (across all orgs), and depth.
pub(super) const GLOBAL_ENTRIES: usize = 4_096;
pub(super) const ORG_ENTRIES: usize = 256;
pub(super) const USER_ENTRIES: usize = 64;
pub(super) const GLOBAL_BYTES: usize = 128 * 1024 * 1024;
pub(super) const ORG_BYTES: usize = 32 * 1024 * 1024;
pub(super) const USER_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_DEPTH: usize = 16;

/// Maximum size of one OS/client metadata file (`.DS_Store`, `._*`, `.obsidian/**`, etc.).
pub(crate) const MAX_METADATA_SCRATCH_BYTES: usize = 64 * 1024;
/// Maximum size of one atomic-save temp file (`*.tmp`, `*.swp`, `.~*`).
pub(crate) const MAX_ATOMIC_TEMP_BYTES: usize = BODY_MAX_BYTES;
/// In-memory TTL for quarantined metadata and atomic-save temp files (15 min).
pub(super) const SCRATCH_TTL: Duration = Duration::from_mins(15);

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
    /// Stored behind `Arc<[u8]>` so reads and `PROPFIND` clone in O(1) under the mutex.
    Resource { bytes: Arc<[u8]>, etag: String },
}

/// One quarantined metadata or atomic-save entry.
#[derive(Debug, Clone)]
pub(crate) struct ScratchEntry {
    pub(crate) kind: ScratchKind,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
    /// Monotonic generation assigned on every create/overwrite/move/copy for race-free checks.
    pub(crate) generation: u64,
    pub(super) expires_at: Instant,
}

impl ScratchEntry {
    pub(super) fn collection(now_ms: i64, now: Instant, generation: u64) -> Self {
        Self {
            kind: ScratchKind::Collection,
            created_at: now_ms,
            updated_at: now_ms,
            generation,
            expires_at: now + SCRATCH_TTL,
        }
    }

    pub(super) fn byte_len(&self) -> usize {
        match &self.kind {
            ScratchKind::Collection => 0,
            ScratchKind::Resource { bytes, .. } => bytes.len(),
        }
    }
}

/// Parsed `If-Match` or `If-None-Match` precondition checked atomically under the runtime lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EtagMatchSpec {
    /// Wildcard `*`.
    Any,
    /// List of quoted strong entity tags (e.g. `"abc123"`).
    Tags(Vec<String>),
}

/// Generation expectation pinned when a request carries a bracketed `If` `ETag` precondition.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpectedGeneration {
    /// No bracketed `If` `ETag` generation pin applies.
    #[default]
    Any,
    /// Target must still be absent when committing.
    Absent,
    /// Target must still be at this exact monotonic generation when committing.
    Generation(u64),
}

/// Atomic preconditions and active write-lock tokens verified inside `put_scratch` under
/// the same mutex lock that commits the write.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScratchPutGuard<'a> {
    pub(crate) if_match: Option<EtagMatchSpec>,
    pub(crate) if_none_match: Option<EtagMatchSpec>,
    /// Generation pin for bracketed `If` `ETag` preconditions.
    pub(crate) expected_generation: ExpectedGeneration,
    /// Canonical lock key path (`c:<container_id>/...` or `s:<raw>`); defaults to `key.path`.
    pub(crate) lock_path: Option<&'a str>,
    pub(crate) submitted_tokens: &'a [String],
}

/// Why a scratch mutation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScratchError {
    /// Entry exceeds its class payload ceiling (`413`).
    TooLarge,
    /// Per-user, per-org, or global scratch entry/byte/depth cap reached (`507`).
    StorageFull,
    /// Target already exists on `MKCOL`, `PUT` targets a collection, or ancestor is a file (`405`).
    AlreadyExistsOrCollection,
    /// Destination exists with `Overwrite: F` or concurrent modification broke a precondition (`412`).
    PreconditionFailed,
    /// Source scratch entry not found (`404`).
    NotFound,
    /// Invalid recursive transfer such as moving a collection into its own descendant (`403`).
    Forbidden,
    /// A write lock blocks this mutation (`423 Locked`).
    Locked { path: String, kind: DavNodeKind },
}

/// Net capacity delta checked atomically before mutating `VaultState::scratch`.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScratchDelta {
    pub(super) added_entries: usize,
    pub(super) removed_entries: usize,
    pub(super) removed_bytes: usize,
    pub(super) incoming_bytes: usize,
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
        check_scratch_capacity(
            &state,
            key,
            ScratchDelta {
                added_entries: ancestors.len() + 1,
                removed_entries: 0,
                removed_bytes: 0,
                incoming_bytes: 0,
            },
        )?;
        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        let generation = state.next_generation();
        state
            .scratch
            .insert(owned, ScratchEntry::collection(now_ms, now, generation));
        Ok(())
    }

    /// Stores a principal-private metadata or atomic-save file after verifying active write
    /// locks, preconditions, depth, and per-user/per-org/global caps atomically under the
    /// runtime mutex. SHA-256 hashing is performed before acquiring the mutex.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::TooLarge`], [`ScratchError::StorageFull`],
    /// [`ScratchError::AlreadyExistsOrCollection`], [`ScratchError::PreconditionFailed`],
    /// or [`ScratchError::Locked`].
    pub(crate) fn put_scratch(
        &self,
        key: ScratchKey<'_>,
        class: ScratchClass,
        bytes: Vec<u8>,
        now_ms: i64,
        guard: &ScratchPutGuard<'_>,
    ) -> Result<(bool, String), ScratchError> {
        if bytes.len() > class.max_bytes() || bytes.len() > USER_BYTES {
            return Err(ScratchError::TooLarge);
        }
        // Compute SHA-256 and convert to `Arc<[u8]>` outside the mutex to avoid blocking
        // other tenants while hashing up to 8 MiB.
        let etag = sha256_hex(&bytes);
        let shared_bytes: Arc<[u8]> = Arc::from(bytes);
        let byte_len = shared_bytes.len();
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        sweep_scratch(&mut state, now);
        let owned = key.owned();
        let existing = state.scratch.get(&owned);
        let lock_scope = if existing.is_none() {
            WriteLockScope::TargetAndParent
        } else {
            WriteLockScope::TargetOnly
        };
        let lock_key = VaultKey::new(
            key.org_id,
            key.workspace_id,
            guard.lock_path.unwrap_or(key.path),
        );
        if let Err((path, kind)) = check_write_locks_in_state(
            &state.locks,
            lock_key,
            key.user_id,
            lock_scope,
            guard.submitted_tokens,
        ) {
            return Err(ScratchError::Locked { path, kind });
        }
        if let Some(entry) = existing
            && matches!(entry.kind, ScratchKind::Collection)
        {
            return Err(ScratchError::AlreadyExistsOrCollection);
        }
        super::scratch_transfer::verify_scratch_preconditions(existing, guard)?;
        let ancestors = collect_missing_scratch_ancestors(&state, key)?;
        let prev_bytes = existing.map_or(0, ScratchEntry::byte_len);
        let replacing = usize::from(existing.is_some());
        check_scratch_capacity(
            &state,
            key,
            ScratchDelta {
                added_entries: ancestors.len() + 1,
                removed_entries: replacing,
                removed_bytes: prev_bytes,
                incoming_bytes: byte_len,
            },
        )?;

        insert_scratch_ancestors(&mut state, ancestors, now_ms, now);
        let created = if let Some(prev) = state.scratch.remove(&owned) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
            false
        } else {
            true
        };
        let generation = state.next_generation();
        state.scratch_bytes = state.scratch_bytes.saturating_add(byte_len);
        state.scratch.insert(
            owned,
            ScratchEntry {
                kind: ScratchKind::Resource {
                    bytes: shared_bytes,
                    etag: etag.clone(),
                },
                created_at: now_ms,
                updated_at: now_ms,
                generation,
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

    /// Deletes the scratch entry a `MOVE` has promoted, if it is still the one that was
    /// promoted (its `generation`, against a newer concurrent `PUT` at the same path) and no
    /// lock on it has been taken since that the request does not hold.
    pub(crate) fn delete_promoted_scratch(
        &self,
        key: ScratchKey<'_>,
        expected_generation: u64,
        transfer: &ScratchTransfer<'_>,
    ) -> bool {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        sweep_scratch(&mut state, now);
        let lock_key = VaultKey::new(key.org_id, key.workspace_id, transfer.src_lock_path);
        let unlocked = check_write_locks_in_state(
            &state.locks,
            lock_key,
            key.user_id,
            WriteLockScope::SubtreeAndParent,
            transfer.submitted_tokens,
        );
        if unlocked.is_err() {
            return false;
        }
        let owned = key.owned();
        if state
            .scratch
            .get(&owned)
            .is_none_or(|e| e.generation != expected_generation)
        {
            return false;
        }
        if let Some(removed) = state.scratch.remove(&owned) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(removed.byte_len());
            true
        } else {
            false
        }
    }
}

pub(super) fn sweep_scratch(state: &mut VaultState, now: Instant) {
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

pub(super) fn check_scratch_capacity(
    state: &VaultState,
    key: ScratchKey<'_>,
    delta: ScratchDelta,
) -> Result<(), ScratchError> {
    let (mut org_entries, mut org_bytes) = (0_usize, 0_usize);
    let (mut user_entries, mut user_bytes) = (0_usize, 0_usize);
    for (k, entry) in &state.scratch {
        let len = entry.byte_len();
        if k.org_id == key.org_id {
            org_entries += 1;
            org_bytes = org_bytes.saturating_add(len);
        }
        if k.user_id == key.user_id {
            user_entries += 1;
            user_bytes = user_bytes.saturating_add(len);
        }
    }
    let fits = |n: usize, b: usize, max_n: usize, max_b: usize| {
        n.saturating_sub(delta.removed_entries)
            .saturating_add(delta.added_entries)
            <= max_n
            && b.saturating_sub(delta.removed_bytes)
                .saturating_add(delta.incoming_bytes)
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

pub(super) fn same_owner(a: &ScratchPathKey, b: ScratchKey<'_>) -> bool {
    a.org_id == b.org_id && a.workspace_id == b.workspace_id && a.user_id == b.user_id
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
