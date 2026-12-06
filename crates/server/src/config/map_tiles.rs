//! Self-hosted vector basemap configuration (`map_base_path`, `map_tiles_*`).
//!
//! Keeps basemap storage (`PMTiles` archives, PBF glyphs, sprites) physically isolated from
//! organization file storage (`file_storage_path` / `file_storage_s3`) and ensures
//! `map_base_path` is always a same-origin path (never an external hostname).

use std::fmt;
use std::path::{Component, Path, PathBuf};

use anyhow::bail;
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

pub(super) const ENV_KEYS: [(&str, EnvKind); 10] = [
    ("map_base_path", EnvKind::Text),
    ("map_tiles_storage", EnvKind::Text),
    ("map_tiles_path", EnvKind::Text),
    ("map_tiles_s3_bucket", EnvKind::Text),
    ("map_tiles_s3_key_prefix", EnvKind::Text),
    ("map_tiles_s3_endpoint", EnvKind::Text),
    ("map_tiles_s3_region", EnvKind::Text),
    ("map_tiles_s3_https", EnvKind::Flag),
    ("map_tiles_pmtiles_key", EnvKind::Text),
    ("map_tiles_public", EnvKind::Flag),
];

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
            map_tiles_pmtiles_key: DEFAULT_MAP_TILES_PMTILES_KEY.to_owned(),
            map_tiles_public: false,
        }
    }
}

impl fmt::Debug for MapTilesSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapTilesSettings")
            .field("map_base_path", &self.map_base_path)
            .field("map_tiles_storage", &self.map_tiles_storage)
            .field("map_tiles_path", &self.map_tiles_path)
            .field("map_tiles_s3_bucket", &self.map_tiles_s3_bucket)
            .field("map_tiles_s3_key_prefix", &self.map_tiles_s3_key_prefix)
            .field("map_tiles_s3_endpoint", &self.map_tiles_s3_endpoint)
            .field("map_tiles_s3_region", &self.map_tiles_s3_region)
            .field("map_tiles_s3_https", &self.map_tiles_s3_https)
            .field("map_tiles_pmtiles_key", &self.map_tiles_pmtiles_key)
            .field("map_tiles_public", &self.map_tiles_public)
            .finish()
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
                if file_storage == "local"
                    && paths_overlap(&path, Path::new(file_storage_path.trim()))
                {
                    bail!(
                        "map_tiles_path must be outside file_storage_path so basemap assets \
                         stay isolated from organization file storage and garbage collection"
                    );
                }
                MapTilesStorageKind::Local(path)
            }
            "s3" => {
                let s3 = self.resolve_s3(file_storage, file_storage_s3)?;
                MapTilesStorageKind::S3(s3)
            }
            other => {
                bail!(
                    "map_tiles_storage {other:?} is not supported; use \"none\", \"local\", or \"s3\""
                )
            }
        };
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
        let endpoint = if self.map_tiles_s3_endpoint.trim().is_empty() {
            file_storage_s3.endpoint.trim().to_owned()
        } else {
            self.map_tiles_s3_endpoint.trim().to_owned()
        };
        let region = if self.map_tiles_s3_region.trim().is_empty() {
            file_storage_s3.region.trim().to_owned()
        } else {
            self.map_tiles_s3_region.trim().to_owned()
        };
        let https = if self.map_tiles_s3_endpoint.trim().is_empty() {
            file_storage_s3.https
        } else {
            self.map_tiles_s3_https
        };
        let key_prefix = self
            .map_tiles_s3_key_prefix
            .trim()
            .trim_matches('/')
            .to_owned();
        if file_storage == "s3"
            && endpoint.eq_ignore_ascii_case(file_storage_s3.endpoint.trim())
            && bucket == file_storage_s3.bucket.trim()
        {
            let org_prefix = file_storage_s3.key_prefix.trim().trim_matches('/');
            if prefixes_overlap(&key_prefix, org_prefix) {
                bail!(
                    "map_tiles_s3_bucket ({bucket:?}) must be separate from file_storage_s3.bucket \
                     (use a dedicated bucket such as \"fvoci-maps\" or disjoint key prefixes)"
                );
            }
        }
        Ok(S3Config {
            access_key_id: file_storage_s3.access_key_id.clone(),
            secret_access_key: file_storage_s3.secret_access_key.clone(),
            bucket: bucket.to_owned(),
            key_prefix,
            region,
            endpoint,
            https,
            server_side_encryption: false,
            timeout_ms: file_storage_s3.timeout_ms,
            unread: super::UnreadKeys::default(),
        })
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

/// Whether two local directories overlap (same path or one nested inside the other).
fn paths_overlap(a: &Path, b: &Path) -> bool {
    let a = lexical_normalize(a);
    let b = lexical_normalize(b);
    a.starts_with(&b) || b.starts_with(&a)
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
mod tests {
    use super::*;

    #[test]
    fn map_base_path_refuses_external_hosts_and_accepts_same_origin_paths() {
        let s3 = S3Config::default();
        assert_eq!(
            MapTilesSettings::default()
                .check("local", "./files", &s3)
                .expect("default")
                .base_path,
            "/api/geo"
        );
        let tiles = MapTilesSettings {
            map_base_path: "/tiles/".to_owned(),
            ..MapTilesSettings::default()
        }
        .check("local", "./files", &s3)
        .expect("/tiles allowed");
        assert_eq!(tiles.base_path, "/tiles");
        assert!(tiles.basemap_available(), "/tiles assumes edge R2 routing");

        let disabled = MapTilesSettings {
            map_base_path: String::new(),
            ..MapTilesSettings::default()
        }
        .check("local", "./files", &s3)
        .expect("empty disables");
        assert!(!disabled.basemap_available());

        for bad in [
            "https://tiles.example.com",
            "http://localhost/tiles",
            "//cdn.example.com/tiles",
            "/",
            "/tiles/../secret",
            "/tiles?foo=1",
            "tiles",
        ] {
            let err = MapTilesSettings {
                map_base_path: bad.to_owned(),
                ..MapTilesSettings::default()
            }
            .check("local", "./files", &s3)
            .expect_err("must reject bad map_base_path");
            assert!(err.to_string().contains("map_base_path"), "{bad}: {err}");
        }
    }

    #[test]
    fn basemap_storage_must_be_isolated_from_org_file_storage() {
        let org_s3 = S3Config {
            bucket: "fvoci-files".to_owned(),
            endpoint: "account.r2.cloudflarestorage.com".to_owned(),
            region: "auto".to_owned(),
            https: true,
            ..S3Config::default()
        };
        // Dedicated fvoci-maps bucket passes and inherits endpoint/region.
        let dedicated = MapTilesSettings {
            map_tiles_storage: "s3".to_owned(),
            map_tiles_s3_bucket: "fvoci-maps".to_owned(),
            ..MapTilesSettings::default()
        }
        .check("s3", "./files", &org_s3)
        .expect("dedicated bucket ok");
        assert!(dedicated.basemap_available());
        let MapTilesStorageKind::S3(resolved) = dedicated.storage else {
            panic!("expected S3");
        };
        assert_eq!(resolved.bucket, "fvoci-maps");
        assert_eq!(resolved.endpoint, "account.r2.cloudflarestorage.com");
        assert_eq!(resolved.region, "auto");

        // Same bucket without disjoint prefixes is refused.
        let overlap = MapTilesSettings {
            map_tiles_storage: "s3".to_owned(),
            map_tiles_s3_bucket: "fvoci-files".to_owned(),
            ..MapTilesSettings::default()
        }
        .check("s3", "./files", &org_s3)
        .expect_err("overlapping S3 bucket refused");
        assert!(overlap.to_string().contains("separate"));

        // Local basemap inside org file_storage_path is refused.
        let nested_local = MapTilesSettings {
            map_tiles_storage: "local".to_owned(),
            map_tiles_path: "./files/maps".to_owned(),
            ..MapTilesSettings::default()
        }
        .check("local", "./files", &S3Config::default())
        .expect_err("nested local path refused");
        assert!(nested_local.to_string().contains("isolated"));
    }
}
