//! Self-hosted vector basemap configuration (`map_base_path`, `map_tiles_*`).
//!
//! Keeps basemap storage (`PMTiles` archives, PBF glyphs, sprites) physically isolated from
//! organization file storage (`file_storage_path` / `file_storage_s3`) and ensures
//! `map_base_path` is either a same-origin path prefix or an explicit operator-configured
//! HTTPS basemap URL (plus loopback `http://` for local tests).

mod isolation;

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use serde::Deserialize;

use super::{EnvKind, S3Config};
use isolation::check_local_isolation;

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
    /// Same-origin path prefix or explicit operator HTTPS basemap URL
    /// (`/api/geo`, `/tiles`, `https://maps.fvoci.com`, or `""` to disable).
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
    /// Normalized basemap base path (`"/api/geo"`, `"/tiles"`, `"https://maps.fvoci.com"`, or `""` when disabled).
    pub base_path: String,
    /// Explicit basemap origin (`"https://maps.fvoci.com"`) allowed in CSP `connect-src`,
    /// or `None` for same-origin paths and disabled basemaps.
    pub connect_origin: Option<String>,
    /// Isolated read-only storage backend for `/api/geo/*`.
    pub storage: MapTilesStorageKind,
    /// Validated object key for `/api/geo/planet.pmtiles`.
    pub pmtiles_key: String,
    /// Whether `/api/geo/*` is readable without a session or public share token.
    pub public: bool,
}

impl MapTilesPlan {
    /// Explicit external basemap origin to allow in `Content-Security-Policy` `connect-src`,
    /// or `None` when the basemap is same-origin or disabled.
    #[must_use]
    pub fn connect_origin(&self) -> Option<&str> {
        self.connect_origin.as_deref()
    }

    /// Whether the web client has a working self-hosted vector basemap at `base_path`.
    ///
    /// True when `base_path` is enabled and either served externally (such as a direct
    /// first-party R2 custom domain `https://maps.fvoci.com` or edge `/tiles`) or backed
    /// by local/S3 basemap storage on this server.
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
    /// Returns an error if `map_base_path` is invalid, `map_tiles_pmtiles_key`
    /// is invalid, `map_tiles_storage` is unknown, or basemap storage overlaps organization
    /// file storage.
    pub fn check(
        &self,
        file_storage: &str,
        file_storage_path: &str,
        tmp_dir: &Path,
        file_storage_s3: &S3Config,
    ) -> anyhow::Result<MapTilesPlan> {
        let (base_path, connect_origin) = checked_map_base_path(&self.map_base_path)?;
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
            connect_origin,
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

/// Validates and normalizes `map_base_path` as empty, a strict same-origin path prefix,
/// or an explicit HTTPS basemap URL (plus loopback `http://` for local tests).
fn checked_map_base_path(raw: &str) -> anyhow::Result<(String, Option<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((String::new(), None));
    }
    if trimmed.contains(['?', '#', '\\'])
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        bail!("map_base_path {trimmed:?} contains a character a basemap path or URL cannot have");
    }
    if trimmed.starts_with('/') {
        if trimmed.starts_with("//") {
            bail!(
                "map_base_path {trimmed:?} must be a same-origin path starting with a single '/' \
                 or an explicit https:// URL (never a protocol-relative host)"
            );
        }
        let normalized = trimmed.trim_end_matches('/');
        if normalized.is_empty() {
            bail!(
                "map_base_path cannot be \"/\": use a dedicated prefix such as \"/api/geo\" or \"/tiles\""
            );
        }
        if has_invalid_path_segments(normalized) {
            bail!(
                "map_base_path {trimmed:?} must contain normalized path segments without '.' or '..'"
            );
        }
        return Ok((normalized.to_owned(), None));
    }
    if trimmed.contains("://") {
        return checked_map_base_url(trimmed);
    }
    bail!(
        "map_base_path {trimmed:?} must be a same-origin path starting with a single '/' \
         or an explicit https:// URL"
    );
}

/// Validates and normalizes an explicit absolute basemap URL (`https://...` or loopback `http://...`).
fn checked_map_base_url(trimmed: &str) -> anyhow::Result<(String, Option<String>)> {
    let after_scheme = trimmed.split_once("://").map_or("", |(_, rest)| rest);
    let (raw_authority, raw_path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    if raw_authority.contains('@') {
        bail!("map_base_path {trimmed:?} must not contain credentials");
    }
    if raw_path.contains("//") || has_invalid_path_segments(raw_path.trim_end_matches('/')) {
        bail!(
            "map_base_path {trimmed:?} must contain normalized path segments without '//', '.', or '..'"
        );
    }
    let url = reqwest::Url::parse(trimmed)
        .with_context(|| format!("map_base_path {trimmed:?} is not a valid absolute URL"))?;
    if !url.username().is_empty() || url.password().is_some() {
        bail!("map_base_path {trimmed:?} must not contain credentials");
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("map_base_path {trimmed:?} must not contain a query or fragment");
    }
    let Some(host_name) = url.host_str() else {
        bail!("map_base_path {trimmed:?} must name a host");
    };
    let scheme_allowed = match url.scheme() {
        "https" => true,
        "http" => is_loopback_host(host_name),
        _ => false,
    };
    if !scheme_allowed {
        bail!("map_base_path {trimmed:?} must use https:// (or loopback http:// for local tests)");
    }
    let host = match url.port() {
        Some(port) => format!("{host_name}:{port}"),
        None => host_name.to_owned(),
    };
    let origin = format!("{}://{host}", url.scheme());
    if !super::is_policy_origin(&origin) {
        bail!("map_base_path {trimmed:?} names an origin a Content-Security-Policy cannot allow");
    }
    let path = url.path().trim_end_matches('/');
    if has_invalid_path_segments(path) {
        bail!(
            "map_base_path {trimmed:?} must contain normalized path segments without '//', '.', or '..'"
        );
    }
    Ok((format!("{origin}{path}"), Some(origin)))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn has_invalid_path_segments(path: &str) -> bool {
    path.split('/')
        .skip(1)
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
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
