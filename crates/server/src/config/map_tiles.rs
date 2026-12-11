//! Self-hosted vector basemap configuration (`map_base_path`, `map_tiles_*`).
//!
//! Keeps basemap storage (`PMTiles` archives, PBF glyphs, sprites) physically isolated from
//! organization file storage (`file_storage_path` / `file_storage_s3`) and ensures
//! `map_base_path` is always a same-origin path (never an external hostname).

use std::fmt;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, bail};
use serde::Deserialize;

use super::{EnvKind, S3Config};

/// Default same-origin basemap base path served by this server (`/api/geo`).
pub const DEFAULT_MAP_BASE_PATH: &str = "/api/geo";
/// Default basemap backend (`none`, disabling `/api/geo/*` unless configured).
pub const DEFAULT_MAP_TILES_STORAGE: &str = "none";
/// Default dedicated R2/S3 bucket holding full-planet basemap assets.
pub const DEFAULT_MAP_TILES_S3_BUCKET: &str = "fvoci-maps";
/// Default object key for the primary `PMTiles` basemap archive.
pub const DEFAULT_MAP_TILES_PMTILES_KEY: &str = "planet.pmtiles";

pub(super) const ENV_KEYS: [(&str, EnvKind); 12] = [
    ("map_base_path", EnvKind::Text),
    ("map_tiles_storage", EnvKind::Text),
    ("map_tiles_path", EnvKind::Text),
    ("map_tiles_s3_bucket", EnvKind::Text),
    ("map_tiles_s3_key_prefix", EnvKind::Text),
    ("map_tiles_s3_endpoint", EnvKind::Text),
    ("map_tiles_s3_region", EnvKind::Text),
    ("map_tiles_s3_https", EnvKind::Flag),
    ("map_tiles_s3_access_key_id", EnvKind::Text),
    ("map_tiles_s3_secret_access_key", EnvKind::Text),
    ("map_tiles_pmtiles_key", EnvKind::Text),
    ("map_tiles_public", EnvKind::Flag),
];

pub(super) const SECRET_KEYS: [&str; 1] = ["map_tiles_s3_secret_access_key"];

/// Raw basemap settings flattened into [`super::Configuration`].
#[derive(Clone, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct MapTilesSettings {
    /// Same-origin path prefix for vector basemap assets (`/api/geo`, `/tiles`, or `""` to disable).
    pub map_base_path: String,
    /// Read-only storage backend for `/api/geo/*`: `none`, `local`, or `s3`.
    pub map_tiles_storage: String,
    /// Local directory holding `planet.pmtiles`, `fonts/`, and `sprites/` when `map_tiles_storage = "local"`.
    pub map_tiles_path: String,
    /// Dedicated S3/R2 bucket name when `map_tiles_storage = "s3"` (isolated from `file_storage_s3.bucket`).
    pub map_tiles_s3_bucket: String,
    /// Optional key prefix inside the basemap bucket.
    pub map_tiles_s3_key_prefix: String,
    /// Optional S3/R2 endpoint `host[:port]`; empty inherits `file_storage_s3.endpoint`.
    pub map_tiles_s3_endpoint: String,
    /// Optional S3/R2 region; empty inherits `file_storage_s3.region`.
    pub map_tiles_s3_region: String,
    /// Whether to talk to `map_tiles_s3_endpoint` over TLS (used when `map_tiles_s3_endpoint` is set).
    pub map_tiles_s3_https: bool,
    /// Optional S3/R2 access key ID for the basemap bucket; empty inherits `file_storage_s3.access_key_id`.
    pub map_tiles_s3_access_key_id: String,
    /// Optional S3/R2 secret access key for the basemap bucket; empty inherits `file_storage_s3.secret_access_key`.
    /// Never written by `Debug`.
    pub map_tiles_s3_secret_access_key: String,
    /// Object key served for `/api/geo/planet.pmtiles` inside the basemap store.
    pub map_tiles_pmtiles_key: String,
    /// Whether `/api/geo/*` serves public basemap assets without requiring a session or share token.
    pub map_tiles_public: bool,
}

impl Default for MapTilesSettings {
    fn default() -> Self {
        Self {
            map_base_path: DEFAULT_MAP_BASE_PATH.to_owned(),
            map_tiles_storage: DEFAULT_MAP_TILES_STORAGE.to_owned(),
            map_tiles_path: String::new(),
            map_tiles_s3_bucket: DEFAULT_MAP_TILES_S3_BUCKET.to_owned(),
            map_tiles_s3_key_prefix: String::new(),
            map_tiles_s3_endpoint: String::new(),
            map_tiles_s3_region: String::new(),
            map_tiles_s3_https: true,
            map_tiles_s3_access_key_id: String::new(),
            map_tiles_s3_secret_access_key: String::new(),
            map_tiles_pmtiles_key: DEFAULT_MAP_TILES_PMTILES_KEY.to_owned(),
            map_tiles_public: false,
        }
    }
}

impl fmt::Debug for MapTilesSettings {
    /// Leaves out `map_tiles_s3_secret_access_key`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let has_secret = !self.map_tiles_s3_secret_access_key.is_empty();
        f.debug_struct("MapTilesSettings")
            .field("map_base_path", &self.map_base_path)
            .field("map_tiles_storage", &self.map_tiles_storage)
            .field("map_tiles_path", &self.map_tiles_path)
            .field("map_tiles_s3_bucket", &self.map_tiles_s3_bucket)
            .field("map_tiles_s3_key_prefix", &self.map_tiles_s3_key_prefix)
            .field("map_tiles_s3_endpoint", &self.map_tiles_s3_endpoint)
            .field("map_tiles_s3_region", &self.map_tiles_s3_region)
            .field("map_tiles_s3_https", &self.map_tiles_s3_https)
            .field(
                "map_tiles_s3_access_key_id",
                &self.map_tiles_s3_access_key_id,
            )
            .field("has_map_tiles_s3_secret_access_key", &has_secret)
            .field("map_tiles_pmtiles_key", &self.map_tiles_pmtiles_key)
            .field("map_tiles_public", &self.map_tiles_public)
            .finish_non_exhaustive()
    }
}

/// Validated storage selection for `/api/geo/*`.
#[derive(Debug, Clone)]
pub enum MapTilesStorageKind {
    /// Server does not serve `/api/geo/*` (unconfigured or served directly at edge `/tiles`).
    None,
    /// Dedicated read-only local directory outside `file_storage_path`.
    Local(PathBuf),
    /// Dedicated read-only S3/R2 bucket isolated from organization `file_storage_s3`.
    S3(S3Config),
}

/// Checked basemap configuration kept in [`super::Settings`].
#[derive(Debug, Clone)]
pub struct MapTilesPlan {
    /// Normalized same-origin path prefix (`"/api/geo"`, `"/tiles"`, or `""` when disabled).
    pub base_path: String,
    /// Isolated read-only storage backend for `/api/geo/*`.
    pub storage: MapTilesStorageKind,
    /// Validated object key for `/api/geo/planet.pmtiles`.
    pub pmtiles_key: String,
    /// Whether `/api/geo/*` is readable without a session or public share token.
    pub public: bool,
}

impl MapTilesPlan {
    /// Whether the web client has a working same-origin vector basemap at `base_path`.
    ///
    /// True when `base_path` is enabled and either served externally at the same origin
    /// (such as Cloudflare's `/tiles` -> `fvoci-maps` R2 route) or backed by local/S3
    /// basemap storage on this server.
    #[must_use]
    pub fn basemap_available(&self) -> bool {
        !self.base_path.is_empty()
            && (self.base_path != DEFAULT_MAP_BASE_PATH
                || !matches!(self.storage, MapTilesStorageKind::None))
    }
}

impl MapTilesSettings {
    /// Validates basemap settings and verifies storage isolation from organization files.
    ///
    /// # Errors
    ///
    /// Returns an error if `map_base_path` is not a same-origin path, `map_tiles_pmtiles_key`
    /// is invalid, `map_tiles_storage` is unknown, or basemap storage overlaps organization
    /// file storage.
    pub fn check(
        &self,
        file_storage: &str,
        file_storage_path: &str,
        tmp_dir: &Path,
        file_storage_s3: &S3Config,
    ) -> anyhow::Result<MapTilesPlan> {
        let base_path = checked_map_base_path(&self.map_base_path)?;
        let pmtiles_key = checked_pmtiles_key(&self.map_tiles_pmtiles_key)?;
        let storage = match self.map_tiles_storage.trim() {
            "" | "none" => MapTilesStorageKind::None,
            "local" => {
                let raw = self.map_tiles_path.trim();
                if raw.is_empty() {
                    bail!("map_tiles_path must be set when map_tiles_storage is \"local\"");
                }
                let path = PathBuf::from(raw);
                check_local_isolation(&path, file_storage_path, tmp_dir)?;
                MapTilesStorageKind::Local(path)
            }
            "s3" => MapTilesStorageKind::S3(self.resolve_s3(file_storage, file_storage_s3)?),
            other => bail!(
                "map_tiles_storage {other:?} is not supported; use \"none\", \"local\", or \"s3\""
            ),
        };
        if !matches!(storage, MapTilesStorageKind::None) && base_path != DEFAULT_MAP_BASE_PATH {
            bail!(
                "map_tiles_storage {:?} only serves {DEFAULT_MAP_BASE_PATH:?}; set map_base_path \
                 to {DEFAULT_MAP_BASE_PATH:?} or set map_tiles_storage to \"none\" when serving \
                 tiles at {base_path:?}",
                self.map_tiles_storage.trim()
            );
        }
        Ok(MapTilesPlan {
            base_path,
            storage,
            pmtiles_key,
            public: self.map_tiles_public,
        })
    }

    /// Resolves the isolated S3/R2 configuration and enforces bucket/prefix separation.
    fn resolve_s3(
        &self,
        file_storage: &str,
        file_storage_s3: &S3Config,
    ) -> anyhow::Result<S3Config> {
        let bucket = self.map_tiles_s3_bucket.trim();
        if bucket.is_empty() {
            bail!("map_tiles_s3_bucket must be non-empty when map_tiles_storage is \"s3\"");
        }
        let endpoint = pick_non_empty(&self.map_tiles_s3_endpoint, &file_storage_s3.endpoint);
        let region = pick_non_empty(&self.map_tiles_s3_region, &file_storage_s3.region);
        let custom_ep = !self.map_tiles_s3_endpoint.trim().is_empty();
        let https = if custom_ep {
            self.map_tiles_s3_https
        } else {
            file_storage_s3.https
        };
        let key_prefix = checked_s3_prefix(&self.map_tiles_s3_key_prefix)?;

        let map_key_id = self.map_tiles_s3_access_key_id.trim();
        let map_secret = self.map_tiles_s3_secret_access_key.trim();
        let (access_key_id, secret_access_key) =
            match (map_key_id.is_empty(), map_secret.is_empty()) {
                (true, true) => (
                    file_storage_s3.access_key_id.clone(),
                    file_storage_s3.secret_access_key.clone(),
                ),
                (false, false) => (map_key_id.to_owned(), map_secret.to_owned()),
                _ => bail!(
                    "map_tiles_s3_access_key_id and map_tiles_s3_secret_access_key must both be \
                     set or both be empty"
                ),
            };

        let resolved = S3Config {
            access_key_id,
            secret_access_key,
            bucket: bucket.to_owned(),
            key_prefix,
            region,
            endpoint,
            https,
            server_side_encryption: false,
            timeout_ms: file_storage_s3.timeout_ms,
            // The basemaps are read by the server alone: no browser is sent to them.
            public_url: String::new(),
            unread: super::UnreadKeys::default(),
        };
        let same_bucket = resolved
            .bucket
            .eq_ignore_ascii_case(file_storage_s3.bucket.trim());
        let org_prefix = normalize_org_s3_prefix(&file_storage_s3.key_prefix);
        if file_storage == "s3"
            && same_bucket
            && normalized_s3_endpoint(&resolved) == normalized_s3_endpoint(file_storage_s3)
            && prefixes_overlap(&resolved.key_prefix, &org_prefix)
        {
            bail!(
                "map_tiles_s3_bucket ({bucket:?}) must be separate from file_storage_s3.bucket \
                 (use a dedicated bucket such as \"fvoci-maps\" or disjoint key prefixes)"
            );
        }
        Ok(resolved)
    }
}

fn pick_non_empty(primary: &str, fallback: &str) -> String {
    let trimmed = primary.trim();
    if trimmed.is_empty() {
        fallback.trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Ensures `map_tiles_path` does not overlap organization `file_storage_path` or any
/// temporary cleanup directory (`tmp_dir`, `tmp_dir/uploads`, `tmp_dir/exports`), even
/// when organization files use S3.
fn check_local_isolation(
    map_tiles_path: &Path,
    file_storage_path: &str,
    tmp_dir: &Path,
) -> anyhow::Result<()> {
    let files_trimmed = file_storage_path.trim();
    if !files_trimmed.is_empty() && paths_overlap(map_tiles_path, Path::new(files_trimmed))? {
        bail!(
            "map_tiles_path must be outside file_storage_path so basemap assets stay isolated \
             from organization file storage and garbage collection"
        );
    }
    for (label, reserved) in [
        ("tmp_path", tmp_dir.to_path_buf()),
        ("tmp_path/uploads", tmp_dir.join("uploads")),
        ("tmp_path/exports", tmp_dir.join("exports")),
    ] {
        if paths_overlap(map_tiles_path, &reserved)? {
            bail!(
                "map_tiles_path must be outside {label} so basemap assets stay isolated from \
                 temporary upload and export cleanup"
            );
        }
    }
    Ok(())
}

/// Validates and normalizes `map_tiles_s3_key_prefix`, rejecting empty internal segments
/// (`a//b`), `.`, `..`, and backslashes.
fn checked_s3_prefix(raw: &str) -> anyhow::Result<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if !fvoci_model::is_storage_path(trimmed) {
        bail!(
            "map_tiles_s3_key_prefix {raw:?} must not contain empty segments ('//'), '.', '..', \
             or backslashes"
        );
    }
    Ok(trimmed.to_owned())
}

/// Normalizes `file_storage_s3.key_prefix` the same way `object_store::path::Path` does so
/// redundant slashes in organization settings cannot bypass prefix-overlap checks.
fn normalize_org_s3_prefix(raw: &str) -> String {
    raw.trim()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Normalizes an S3/R2 endpoint host for overlap comparisons, mapping empty endpoints to
/// the region's default AWS S3 hostname and stripping default HTTP(S) ports.
fn normalized_s3_endpoint(s3: &S3Config) -> String {
    let lower = s3
        .endpoint
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let (without_scheme, default_port) = if let Some(rest) = lower.strip_prefix("https://") {
        (rest, ":443")
    } else if let Some(rest) = lower.strip_prefix("http://") {
        (rest, ":80")
    } else {
        (lower.as_str(), if s3.https { ":443" } else { ":80" })
    };
    let host = without_scheme
        .strip_suffix(default_port)
        .unwrap_or(without_scheme);
    let region = s3.region.trim().to_ascii_lowercase();
    match host {
        "" if region.is_empty() => "s3.us-east-1.amazonaws.com".to_owned(),
        "" => format!("s3.{region}.amazonaws.com"),
        "s3.amazonaws.com" => "s3.us-east-1.amazonaws.com".to_owned(),
        _ => host
            .strip_prefix("s3.dualstack.")
            .map_or_else(|| host.to_owned(), |rest| format!("s3.{rest}")),
    }
}

/// Validates and normalizes `map_base_path` as a strict same-origin path (or empty).
fn checked_map_base_path(raw: &str) -> anyhow::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if !trimmed.starts_with('/') || trimmed.starts_with("//") {
        bail!(
            "map_base_path {trimmed:?} must be a same-origin path starting with a single '/' \
             (never an external URL or protocol-relative host)"
        );
    }
    if trimmed.contains(['?', '#', '\\'])
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        bail!("map_base_path {trimmed:?} contains a character a path prefix cannot have");
    }
    let normalized = trimmed.trim_end_matches('/');
    if normalized.is_empty() {
        bail!(
            "map_base_path cannot be \"/\": use a dedicated prefix such as \"/api/geo\" or \"/tiles\""
        );
    }
    if normalized
        .split('/')
        .skip(1)
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        bail!(
            "map_base_path {trimmed:?} must contain normalized path segments without '.' or '..'"
        );
    }
    Ok(normalized.to_owned())
}

/// Validates `map_tiles_pmtiles_key` as a normalized storage key ending in `.pmtiles`.
fn checked_pmtiles_key(raw: &str) -> anyhow::Result<String> {
    let key = raw.trim();
    if !fvoci_model::is_storage_path(key)
        || !Path::new(key)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pmtiles"))
    {
        bail!("map_tiles_pmtiles_key {key:?} must be a normalized relative key ending in .pmtiles");
    }
    Ok(key.to_owned())
}

/// Normalizes a filesystem path lexically (resolving `.` and `..` without touching disk)
/// so overlap checks work before directories exist.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Resolves `path` to an absolute path by canonicalizing its deepest existing ancestor
/// (resolving symlinks) and lexically normalizing any remaining non-existent tail segments.
fn resolve_for_overlap(path: &Path) -> anyhow::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("resolving working directory for local basemap isolation check")?
            .join(path)
    };
    let all: Vec<Component<'_>> = absolute.components().collect();
    let mut cut = all.len();
    let mut prefix = absolute.clone();
    let mut tail: Vec<Component<'_>> = Vec::new();
    let base = loop {
        match std::fs::canonicalize(&prefix) {
            Ok(resolved) => break resolved,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                if cut <= 1 {
                    break lexical_normalize(&prefix);
                }
                cut -= 1;
                tail.push(all[cut]);
                prefix = all[..cut].iter().collect();
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "checking symlink ancestry of {} for basemap isolation",
                        prefix.display()
                    )
                });
            }
        }
    };
    let mut combined = base;
    combined.extend(tail.into_iter().rev());
    Ok(lexical_normalize(&combined))
}

/// Whether two local directories overlap (same path or one nested inside the other) after
/// normalizing to absolute paths and resolving existing symlink ancestors.
fn paths_overlap(a: &Path, b: &Path) -> anyhow::Result<bool> {
    let a = resolve_for_overlap(a)?;
    let b = resolve_for_overlap(b)?;
    Ok(a.starts_with(&b) || b.starts_with(&a))
}

/// Whether two trimmed S3 key prefixes overlap (an empty prefix covers the whole bucket).
fn prefixes_overlap(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    a == b
        || a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests;
