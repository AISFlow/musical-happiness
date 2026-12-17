//! Bounded TTL in-memory quarantine for OS/client metadata (`.DS_Store`, `._*`,
//! `.obsidian/**`, `.remotely-save*`) and editor atomic-save scratch files (`*.tmp`,
//! `*.swp`, `.~*`) inside `/dav/vault/**`.

use std::path::Path;
use std::time::{Duration, Instant};

use fvoci_model::BODY_MAX_BYTES;
use fvoci_webdav::Overwrite;

use super::locks_scratch::{VaultKey, VaultPathKey, VaultRuntime, VaultState, oldest_key};
use super::sha256_hex;

/// Maximum quarantined scratch entries held in memory at once.
const MAX_SCRATCH_ENTRIES: usize = 1_024;

/// Total byte ceiling across all quarantined scratch entries (16 MiB).
const MAX_SCRATCH_TOTAL_BYTES: usize = 16 * 1024 * 1024;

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
    /// Quarantined scratch file payload.
    Resource {
        bytes: Vec<u8>,
        content_type: String,
        etag: String,
    },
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
    /// Entry exceeds its class or global memory cap (`413`).
    TooLarge,
    /// Target already exists on `MKCOL` or `PUT` tried to overwrite a collection (`405`).
    AlreadyExistsOrCollection,
    /// Destination exists and `Overwrite: F` (`412`).
    PreconditionFailed,
    /// Source scratch entry not found (`404`).
    NotFound,
}

impl VaultRuntime {
    /// Reads one quarantined scratch entry if present and unexpired.
    #[must_use]
    pub(crate) fn get_scratch(&self, key: VaultKey<'_>) -> Option<ScratchEntry> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        state.scratch.get(&key.owned()).cloned()
    }

    /// Lists direct unexpired scratch children directly under `parent` (empty path for root).
    #[must_use]
    pub(crate) fn list_scratch_children(
        &self,
        parent: VaultKey<'_>,
    ) -> Vec<(String, ScratchEntry)> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let mut out = Vec::new();
        for (entry_key, entry) in &state.scratch {
            if entry_key.org_id != parent.org_id || entry_key.workspace_id != parent.workspace_id {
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
    /// Returns [`ScratchError::AlreadyExistsOrCollection`] if it already exists.
    pub(crate) fn mkcol_scratch(&self, key: VaultKey<'_>, now_ms: i64) -> Result<(), ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let owned = key.owned();
        if state.scratch.contains_key(&owned) {
            return Err(ScratchError::AlreadyExistsOrCollection);
        }
        evict_scratch_if_needed(&mut state, 0);
        state.scratch.insert(
            owned,
            ScratchEntry {
                kind: ScratchKind::Collection,
                created_at: now_ms,
                updated_at: now_ms,
                expires_at: now + SCRATCH_TTL,
            },
        );
        Ok(())
    }

    /// Stores a quarantined metadata or atomic-save file, auto-creating intermediate scratch
    /// collections (such as `.obsidian/`) when needed. Returns `(created, etag)`.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::TooLarge`] when over the class limit or
    /// [`ScratchError::AlreadyExistsOrCollection`] if target is a scratch collection.
    pub(crate) fn put_scratch(
        &self,
        key: VaultKey<'_>,
        class: ScratchClass,
        content_type: String,
        bytes: Vec<u8>,
        now_ms: i64,
    ) -> Result<(bool, String), ScratchError> {
        if bytes.len() > class.max_bytes() || bytes.len() > MAX_SCRATCH_TOTAL_BYTES {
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
        ensure_scratch_ancestors(&mut state, key, now_ms, now);
        let created = if let Some(prev) = state.scratch.remove(&owned) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
            false
        } else {
            true
        };
        evict_scratch_if_needed(&mut state, bytes.len());
        let etag = sha256_hex(&bytes);
        state.scratch_bytes = state.scratch_bytes.saturating_add(bytes.len());
        state.scratch.insert(
            owned,
            ScratchEntry {
                kind: ScratchKind::Resource {
                    bytes,
                    content_type,
                    etag: etag.clone(),
                },
                created_at: now_ms,
                updated_at: now_ms,
                expires_at: now + SCRATCH_TTL,
            },
        );
        Ok((created, etag))
    }

    /// Deletes a quarantined scratch entry (and descendants if a collection).
    pub(crate) fn delete_scratch(&self, key: VaultKey<'_>) -> bool {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let prefix = format!("{}/", key.path);
        let keys: Vec<VaultPathKey> = state
            .scratch
            .keys()
            .filter(|k| {
                k.org_id == key.org_id
                    && k.workspace_id == key.workspace_id
                    && (k.path == key.path || k.path.starts_with(&prefix))
            })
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

    /// Moves a scratch resource to another scratch path. Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::NotFound`] or [`ScratchError::PreconditionFailed`].
    pub(crate) fn move_scratch(
        &self,
        src: VaultKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let src_key = src.owned();
        let dst_key = VaultKey::new(src.org_id, src.workspace_id, dst_path).owned();
        if !state.scratch.contains_key(&src_key) {
            return Err(ScratchError::NotFound);
        }
        let exists = state.scratch.contains_key(&dst_key);
        if exists && overwrite != Overwrite::Allowed {
            return Err(ScratchError::PreconditionFailed);
        }
        if let Some(prev) = state.scratch.remove(&dst_key) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
        }
        let mut entry = state.scratch.remove(&src_key).expect("checked above");
        entry.updated_at = now_ms;
        entry.expires_at = now + SCRATCH_TTL;
        state.scratch.insert(dst_key, entry);
        Ok(!exists)
    }

    /// Copies a scratch resource to another scratch path. Returns `true` if destination was created.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::NotFound`], [`ScratchError::PreconditionFailed`], or [`ScratchError::TooLarge`].
    pub(crate) fn copy_scratch(
        &self,
        src: VaultKey<'_>,
        dst_path: &str,
        overwrite: Overwrite,
        now_ms: i64,
    ) -> Result<bool, ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_scratch(&mut state, now);
        let src_key = src.owned();
        let dst_key = VaultKey::new(src.org_id, src.workspace_id, dst_path).owned();
        let Some(mut entry) = state.scratch.get(&src_key).cloned() else {
            return Err(ScratchError::NotFound);
        };
        let exists = state.scratch.contains_key(&dst_key);
        if exists && overwrite != Overwrite::Allowed {
            return Err(ScratchError::PreconditionFailed);
        }
        let len = entry.byte_len();
        if len > MAX_SCRATCH_TOTAL_BYTES {
            return Err(ScratchError::TooLarge);
        }
        if let Some(prev) = state.scratch.remove(&dst_key) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(prev.byte_len());
        }
        evict_scratch_if_needed(&mut state, len);
        entry.updated_at = now_ms;
        entry.expires_at = now + SCRATCH_TTL;
        state.scratch_bytes = state.scratch_bytes.saturating_add(len);
        state.scratch.insert(dst_key, entry);
        Ok(!exists)
    }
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

fn evict_scratch_if_needed(state: &mut VaultState, incoming: usize) {
    while (state.scratch.len() >= MAX_SCRATCH_ENTRIES
        || state.scratch_bytes.saturating_add(incoming) > MAX_SCRATCH_TOTAL_BYTES)
        && let Some(oldest) = oldest_key(&state.scratch, |e| e.expires_at)
    {
        if let Some(removed) = state.scratch.remove(&oldest) {
            state.scratch_bytes = state.scratch_bytes.saturating_sub(removed.byte_len());
        }
    }
}

fn ensure_scratch_ancestors(state: &mut VaultState, key: VaultKey<'_>, now_ms: i64, now: Instant) {
    let parts: Vec<&str> = key.path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 1 {
        return;
    }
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
        let anc = VaultKey::new(key.org_id, key.workspace_id, &prefix).owned();
        state.scratch.entry(anc).or_insert(ScratchEntry {
            kind: ScratchKind::Collection,
            created_at: now_ms,
            updated_at: now_ms,
            expires_at: now + SCRATCH_TTL,
        });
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
