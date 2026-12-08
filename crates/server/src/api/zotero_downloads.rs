//! Public Zotero bootstrap plugin downloads: `/downloads/zotero/fvoci.xpi` and
//! `/downloads/zotero/updates.json`.
//!
//! Serves the deterministic `.xpi` compiled into the server binary, with `Content-Disposition`
//! formatted strictly through [`crate::api::disposition::content_disposition`], and renders
//! `updates.json` carrying the exact SHA-256 hash and compatibility bounds extracted from the
//! served `.xpi`'s `manifest.json`.

use std::collections::BTreeMap;
use std::io::{Cursor, Read as _};
use std::sync::LazyLock;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use fvoci_model::{CleanFilename, Sha256Digest};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::disposition::{Disposition, content_disposition};
use crate::app::App;
use crate::error::AppError;

/// Route prefix where Zotero plugin downloads are mounted.
pub(crate) const PREFIX: &str = "/downloads/zotero";

/// Deterministic `.xpi` built from `tools/zotero-plugin/` via `cargo xtask zotero-plugin --write`.
const XPI_BYTES: &[u8] = include_bytes!("../../assets/zotero/fvoci.xpi");

const XPI_FILENAME: &str = "fvoci.xpi";
const XPI_CONTENT_TYPE: &str = "application/x-xpinstall";

#[derive(Debug, Deserialize)]
struct EmbeddedManifest {
    version: String,
    applications: EmbeddedApplications,
}

#[derive(Debug, Deserialize)]
struct EmbeddedApplications {
    zotero: EmbeddedZoteroApp,
}

#[derive(Debug, Deserialize)]
struct EmbeddedZoteroApp {
    id: String,
    strict_min_version: String,
    strict_max_version: String,
}

/// Parsed metadata and digest of the embedded `.xpi` archive.
#[derive(Debug)]
struct BundleInfo {
    addon_id: String,
    version: String,
    strict_min_version: String,
    strict_max_version: String,
    sha256_hex: String,
    etag: String,
}

static BUNDLE_INFO: LazyLock<BundleInfo> = LazyLock::new(|| {
    let manifest = read_embedded_manifest(XPI_BYTES);
    let digest_bytes: [u8; 32] = Sha256::digest(XPI_BYTES).into();
    let sha256_hex = Sha256Digest::from(digest_bytes).to_hex();
    let etag = format!("\"{sha256_hex}\"");
    BundleInfo {
        addon_id: manifest.applications.zotero.id,
        version: manifest.version,
        strict_min_version: manifest.applications.zotero.strict_min_version,
        strict_max_version: manifest.applications.zotero.strict_max_version,
        sha256_hex,
        etag,
    }
});

fn read_embedded_manifest(xpi: &[u8]) -> EmbeddedManifest {
    let mut archive = zip::ZipArchive::new(Cursor::new(xpi))
        .expect("embedded fvoci.xpi must be a valid zip archive");
    let mut entry = archive
        .by_name("manifest.json")
        .expect("embedded fvoci.xpi must contain manifest.json");
    let mut raw = String::new();
    entry
        .read_to_string(&mut raw)
        .expect("manifest.json in fvoci.xpi must be UTF-8");
    serde_json::from_str(&raw).expect("manifest.json in fvoci.xpi must parse cleanly")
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

/// Public router mounted at [`PREFIX`] (`/downloads/zotero`).
pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/fvoci.xpi", get(handle_download_xpi))
        .route("/updates.json", get(handle_updates_json))
}

/// Renders the update manifest JSON for `server_url`.
fn build_updates_manifest(server_url: &str) -> ZoteroUpdateManifest {
    let info = &*BUNDLE_INFO;
    let base = server_url.trim_end_matches('/');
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

async fn handle_download_xpi(headers: HeaderMap) -> Result<Response, AppError> {
    let info = &*BUNDLE_INFO;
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
        Body::from(XPI_BYTES),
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

    #[test]
    fn updates_json_hash_and_bounds_match_embedded_xpi_and_source_manifest() {
        let manifest = build_updates_manifest("https://fvoci.example.com");
        let manifest_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/zotero-plugin/manifest.json");
        let source_raw =
            std::fs::read_to_string(&manifest_path).expect("source manifest.json readable");
        let source: EmbeddedManifest =
            serde_json::from_str(&source_raw).expect("source manifest.json parses");

        let addon = manifest
            .addons
            .get(&source.applications.zotero.id)
            .expect("addon id present in updates.json");
        assert_eq!(addon.updates.len(), 1);
        let entry = &addon.updates[0];
        assert_eq!(entry.version, source.version);
        assert_eq!(
            entry.update_link,
            "https://fvoci.example.com/downloads/zotero/fvoci.xpi"
        );
        let expected_hash = format!(
            "sha256:{}",
            Sha256Digest::from(<[u8; 32]>::from(Sha256::digest(XPI_BYTES))).to_hex()
        );
        assert_eq!(entry.update_hash, expected_hash);
        assert_eq!(
            entry.applications.zotero.strict_min_version,
            source.applications.zotero.strict_min_version
        );
        assert_eq!(
            entry.applications.zotero.strict_max_version,
            source.applications.zotero.strict_max_version
        );
    }
}
