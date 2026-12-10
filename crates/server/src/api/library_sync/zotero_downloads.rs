//! Public Zotero bootstrap plugin downloads: `/downloads/zotero/fvoci.xpi` and
//! `/downloads/zotero/updates.json`.
//!
//! Serves a deterministic `.xpi` built from the embedded generic bundle, injecting
//! `applications.zotero.update_url` from the configured HTTPS `server_url` (or omitting
//! `update_url` on non-HTTPS instances so self-hosted installs never phone home to an
//! external host). Both `ETag` and `updates.json`'s `update_hash` hash the exact served
//! `.xpi` bytes.

use std::collections::BTreeMap;
use std::io::{Cursor, Read as _, Write as _};
use std::sync::{Arc, LazyLock, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use fvoci_model::{CleanFilename, Sha256Digest};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::api::disposition::{Disposition, content_disposition};
use crate::app::App;
use crate::error::AppError;

/// Route prefix where Zotero plugin downloads are mounted.
pub(crate) const PREFIX: &str = "/downloads/zotero";

/// Deterministic `.xpi` built from `tools/zotero-plugin/` via `cargo xtask zotero-plugin --write`.
const XPI_BYTES: &[u8] = include_bytes!("../../../assets/zotero/fvoci.xpi");

const XPI_FILENAME: &str = "fvoci.xpi";
const XPI_CONTENT_TYPE: &str = "application/x-xpinstall";

/// Upper bound on cached `(server_url -> ServedBundle)` entries (1 in production).
const SERVED_CACHE_CAP: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginManifest {
    manifest_version: u32,
    name: String,
    version: String,
    description: String,
    author: String,
    homepage_url: String,
    applications: PluginApplications,
    #[serde(flatten)]
    other: OtherKeys,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginApplications {
    zotero: PluginZoteroApp,
    #[serde(flatten)]
    other: OtherKeys,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginZoteroApp {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update_url: Option<String>,
    strict_min_version: String,
    strict_max_version: String,
    #[serde(flatten)]
    other: OtherKeys,
}

/// The keys of a part of `manifest.json` the server does not read, written back as they
/// were: the manifest served over HTTPS, rewritten, says all the committed one says, as
/// the one served over HTTP, the committed bytes, does.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
struct OtherKeys(serde_json::Map<String, serde_json::Value>);

/// Deterministic served `.xpi` bytes paired with their parsed manifest metadata and SHA-256.
#[derive(Debug)]
struct ServedBundle {
    addon_id: String,
    version: String,
    strict_min_version: String,
    strict_max_version: String,
    xpi_bytes: Bytes,
    sha256_hex: String,
    etag: String,
}

static SERVED_CACHE: LazyLock<Mutex<BTreeMap<String, Arc<ServedBundle>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

fn https_update_url(server_url: &str) -> Option<String> {
    let base = server_url.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(base).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    Some(format!("{base}{PREFIX}/updates.json"))
}

fn build_served_bundle(server_url: &str) -> ServedBundle {
    let update_url = https_update_url(server_url);
    let mut archive = ZipArchive::new(Cursor::new(XPI_BYTES))
        .expect("embedded fvoci.xpi must be a valid zip archive");
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(archive.len());
    let mut manifest: Option<PluginManifest> = None;
    let mut manifest_changed = false;

    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).expect("embedded zip entry readable");
        let name = entry
            .name()
            .expect("embedded zip entry name is UTF-8")
            .into_owned();
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .expect("embedded zip entry bytes readable");
        if name == "manifest.json" {
            let mut parsed: PluginManifest =
                serde_json::from_slice(&buf).expect("embedded manifest.json must parse cleanly");
            manifest_changed = parsed.applications.zotero.update_url != update_url;
            parsed
                .applications
                .zotero
                .update_url
                .clone_from(&update_url);
            let mut rewritten =
                serde_json::to_vec_pretty(&parsed).expect("manifest.json serializes");
            rewritten.push(b'\n');
            manifest = Some(parsed);
            entries.push((name, rewritten));
        } else {
            entries.push((name, buf));
        }
    }
    let manifest = manifest.expect("embedded fvoci.xpi must contain manifest.json");
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let xpi_bytes = if manifest_changed {
        Bytes::from(repack_deterministic_xpi(&entries))
    } else {
        Bytes::from_static(XPI_BYTES)
    };
    let digest_bytes: [u8; 32] = Sha256::digest(&xpi_bytes).into();
    let sha256_hex = Sha256Digest::from(digest_bytes).to_hex();
    let etag = format!("\"{sha256_hex}\"");
    ServedBundle {
        addon_id: manifest.applications.zotero.id,
        version: manifest.version,
        strict_min_version: manifest.applications.zotero.strict_min_version,
        strict_max_version: manifest.applications.zotero.strict_max_version,
        xpi_bytes,
        sha256_hex,
        etag,
    }
}

fn repack_deterministic_xpi(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let fixed_time =
        DateTime::from_date_and_time(2020, 1, 1, 0, 0, 0).expect("fixed DOS timestamp is valid");
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(fixed_time)
        .unix_permissions(0o644);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (name, bytes) in entries {
            writer
                .start_file(name, options)
                .expect("start deterministic xpi entry");
            writer
                .write_all(bytes)
                .expect("write deterministic xpi entry");
        }
        writer.finish().expect("finish deterministic xpi archive");
    }
    cursor.into_inner()
}

fn served_bundle(server_url: &str) -> Arc<ServedBundle> {
    let key = https_update_url(server_url).unwrap_or_default();
    let mut cache = SERVED_CACHE
        .lock()
        .expect("zotero served bundle cache mutex poisoned");
    if let Some(cached) = cache.get(&key) {
        return Arc::clone(cached);
    }
    let built = Arc::new(build_served_bundle(server_url));
    if cache.len() >= SERVED_CACHE_CAP {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&built));
    built
}

/// Mozilla/Zotero JSON update manifest served at `/downloads/zotero/updates.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoteroUpdateManifest {
    /// Add-on update entries keyed by Gecko add-on ID.
    pub(crate) addons: BTreeMap<String, ZoteroAddonUpdates>,
}

/// Update list for one Zotero add-on ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoteroAddonUpdates {
    /// Published update records.
    pub(crate) updates: Vec<ZoteroUpdateEntry>,
}

/// Single release record in `updates.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoteroUpdateEntry {
    /// Plugin version string matching `manifest.json`.
    pub(crate) version: String,
    /// Absolute download URL to `/downloads/zotero/fvoci.xpi`.
    pub(crate) update_link: String,
    /// `sha256:<hex>` integrity digest of the served `.xpi`.
    pub(crate) update_hash: String,
    /// Target Zotero compatibility bounds.
    pub(crate) applications: ZoteroUpdateApps,
}

/// Compatibility container inside an update entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoteroUpdateApps {
    /// Zotero minimum and maximum version bounds.
    pub(crate) zotero: ZoteroUpdateTarget,
}

/// Zotero `strict_min_version` / `strict_max_version` bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ZoteroUpdateTarget {
    /// Minimum compatible Zotero version.
    pub(crate) strict_min_version: String,
    /// Maximum compatible Zotero version.
    pub(crate) strict_max_version: String,
}

/// The routers beside `/api/v1`, with their full paths: WebDAV, and at [`PREFIX`] the
/// plugin that Zotero, a WebDAV client of the server, installs and updates from.
pub(crate) fn beside_api() -> Router<App> {
    Router::new()
        .nest(crate::api::dav::PREFIX, crate::api::dav::router())
        .nest(PREFIX, router())
}

/// Public router mounted at [`PREFIX`] (`/downloads/zotero`).
fn router() -> Router<App> {
    Router::new()
        .route("/fvoci.xpi", get(handle_download_xpi))
        .route("/updates.json", get(handle_updates_json))
}

/// Renders the update manifest JSON for `server_url`.
fn build_updates_manifest(server_url: &str) -> ZoteroUpdateManifest {
    let info = served_bundle(server_url);
    let base = server_url.trim().trim_end_matches('/');
    let entry = ZoteroUpdateEntry {
        version: info.version.clone(),
        update_link: format!("{base}{PREFIX}/{XPI_FILENAME}"),
        update_hash: format!("sha256:{}", info.sha256_hex),
        applications: ZoteroUpdateApps {
            zotero: ZoteroUpdateTarget {
                strict_min_version: info.strict_min_version.clone(),
                strict_max_version: info.strict_max_version.clone(),
            },
        },
    };
    let mut addons = BTreeMap::new();
    addons.insert(
        info.addon_id.clone(),
        ZoteroAddonUpdates {
            updates: vec![entry],
        },
    );
    ZoteroUpdateManifest { addons }
}

fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| raw.split(',').any(|part| part.trim() == etag))
}

async fn handle_download_xpi(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let info = served_bundle(&app.config().server_url);
    let etag_val = HeaderValue::from_str(&info.etag)
        .map_err(|err| AppError::internal(format_args!("invalid xpi ETag: {err}")))?;
    if matches_etag(&headers, &info.etag) {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [
                (ETAG, etag_val),
                (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            ],
            Body::empty(),
        )
            .into_response());
    }
    let clean = CleanFilename::parse(XPI_FILENAME)
        .map_err(|err| AppError::internal(format_args!("invalid xpi filename: {err}")))?;
    let (disp_name, disp_val) = content_disposition(Disposition::Attachment, &clean)?;
    Ok((
        StatusCode::OK,
        [
            (CONTENT_TYPE, HeaderValue::from_static(XPI_CONTENT_TYPE)),
            (disp_name, disp_val),
            (ETAG, etag_val),
            (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        Body::from(info.xpi_bytes.clone()),
    )
        .into_response())
}

async fn handle_updates_json(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let manifest = build_updates_manifest(&app.config().server_url);
    let body = serde_json::to_vec(&manifest)
        .map_err(|err| AppError::internal(format_args!("encoding updates.json failed: {err}")))?;
    let digest: [u8; 32] = Sha256::digest(&body).into();
    let etag = format!("\"{}\"", Sha256Digest::from(digest).to_hex());
    let etag_val = HeaderValue::from_str(&etag)
        .map_err(|err| AppError::internal(format_args!("invalid updates ETag: {err}")))?;
    if matches_etag(&headers, &etag) {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [
                (ETAG, etag_val),
                (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            ],
            Body::empty(),
        )
            .into_response());
    }
    Ok((
        StatusCode::OK,
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            ),
            (ETAG, etag_val),
            (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        Body::from(body),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_from_xpi(bytes: &[u8]) -> PluginManifest {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid zip");
        let mut raw = String::new();
        archive
            .by_name("manifest.json")
            .expect("manifest.json")
            .read_to_string(&mut raw)
            .expect("read manifest");
        serde_json::from_str(&raw).expect("parse manifest")
    }

    #[test]
    fn https_server_rewrites_update_url_deterministically_and_matches_updates_hash() {
        let url = "https://lab.example.edu/fvoci";
        let first = build_served_bundle(url);
        let second = build_served_bundle(url);
        assert_eq!(first.xpi_bytes, second.xpi_bytes, "deterministic rewrite");
        assert_eq!(first.sha256_hex, second.sha256_hex);

        let served_manifest = manifest_from_xpi(&first.xpi_bytes);
        assert_eq!(
            served_manifest.applications.zotero.update_url.as_deref(),
            Some("https://lab.example.edu/fvoci/downloads/zotero/updates.json")
        );

        let updates = build_updates_manifest(url);
        let entry = &updates.addons[&served_manifest.applications.zotero.id].updates[0];
        assert_eq!(entry.version, served_manifest.version);
        assert_eq!(
            entry.update_link,
            "https://lab.example.edu/fvoci/downloads/zotero/fvoci.xpi"
        );
        assert_eq!(entry.update_hash, format!("sha256:{}", first.sha256_hex));
    }

    #[test]
    fn padded_server_url_yields_the_same_update_links_as_the_trimmed_one() {
        let padded = build_updates_manifest("  https://lab.example.edu/fvoci/ \n");
        let trimmed = build_updates_manifest("https://lab.example.edu/fvoci");
        assert_eq!(
            padded, trimmed,
            "whitespace around server_url never reaches a link"
        );
        let entry = padded.addons.values().next().expect("one add-on entry");
        assert_eq!(
            entry.updates[0].update_link,
            "https://lab.example.edu/fvoci/downloads/zotero/fvoci.xpi"
        );
    }

    #[test]
    fn https_rewrite_keeps_every_manifest_key_the_server_does_not_read() {
        let committed = serde_json::json!({
            "manifest_version": 2,
            "name": "fvoci",
            "version": "1.0.0",
            "description": "d",
            "author": "a",
            "homepage_url": "https://fvoci.dev",
            "icons": {"48": "icon.svg"},
            "applications": {
                "zotero": {
                    "id": "fvoci@fvoci.dev",
                    "strict_min_version": "10.0",
                    "strict_max_version": "10.0.*",
                    "update_url": "https://old.example/updates.json",
                    "later_key": true
                },
                "gecko": {"id": "fvoci@fvoci.dev"}
            }
        });
        let parsed: PluginManifest =
            serde_json::from_value(committed.clone()).expect("a manifest with more keys");
        let written = serde_json::to_value(&parsed).expect("written back");
        assert_eq!(written, committed, "no key is dropped on the way through");
    }

    #[test]
    fn http_dev_server_omits_update_url_and_never_phones_home() {
        let http_bundle = build_served_bundle("http://127.0.0.1:8080");
        let manifest = manifest_from_xpi(&http_bundle.xpi_bytes);
        assert_eq!(manifest.applications.zotero.update_url, None);
        let updates = build_updates_manifest("http://127.0.0.1:8080");
        let entry = &updates.addons[&manifest.applications.zotero.id].updates[0];
        assert_eq!(
            entry.update_hash,
            format!("sha256:{}", http_bundle.sha256_hex)
        );
    }
}
