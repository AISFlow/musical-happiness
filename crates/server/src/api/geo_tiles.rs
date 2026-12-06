//! Same-origin self-hosted vector basemap streaming under `/api/geo/*`.
//!
//! Serves `PMTiles` archives via strictly bounded HTTP `Range` (`206 Partial Content`,
//! `<= 4 MiB` per slice) alongside PBF font glyphs and light/dark sprites from an
//! isolated read-only [`crate::storage::BasemapStore`] in `O(1)` memory. Refuses
//! unbounded full-archive downloads of `.pmtiles` and honors `org_wall` session /
//! public-link boundaries unless `map_tiles_public` is explicitly enabled.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_MATCH,
    RANGE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use fvoci_model::ContainerKind;
use serde_json::Value;

use super::ApiResult;
use super::etag::if_none_match_matches;
use super::query::parse_query_map;
use super::session::{self, optional_session_of};
use crate::app::App;
use crate::client_address::ClientAddress;
use crate::error::AppError;
use crate::storage::{BasemapMeta, BasemapStore, StorageError};

/// Route prefix where the server serves self-hosted basemap assets.
pub(crate) const PREFIX: &str = "/api/geo";

/// Hard upper bound for any single HTTP byte-range slice on `/api/geo/*`: 4 MiB.
pub(crate) const MAX_RANGE_BYTES: u64 = 4 * 1024 * 1024;

/// Hard upper bound for a whole non-range glyph or sprite asset on `/api/geo/*`: 4 MiB.
const MAX_ASSET_BYTES: u64 = 4 * 1024 * 1024;

/// Maximum characters allowed in a fontstack path segment (e.g. `Noto Sans Regular`).
const MAX_FONTSTACK_LEN: usize = 128;

/// Cache policy determined by the active basemap access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheScope {
    /// `map_tiles_public = true`: edge-cacheable public OSM/Protomaps basemap bytes.
    Public,
    /// Authenticated or public-link-authorized read: browser-cacheable, never shared-proxy cached.
    Private,
}

impl CacheScope {
    const fn header_value(self) -> HeaderValue {
        match self {
            Self::Public => HeaderValue::from_static("public, max-age=86400"),
            Self::Private => HeaderValue::from_static("private, max-age=3600"),
        }
    }
}

/// Result of parsing a strictly bounded `Range: bytes=start-end` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundedRange {
    /// Valid slice `start..=end` within `size` and at most `max_bytes` long.
    Satisfiable { start: u64, end: u64 },
    /// Syntactically valid range whose requested length exceeds `max_bytes`.
    Oversized,
    /// Well-formed range outside `0..size` (or empty object).
    OutOfBounds,
    /// Missing explicit bounds, suffix range, multi-range, or malformed syntax.
    Invalid,
}

/// Router mounted at [`PREFIX`] (`/api/geo`).
pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/planet.pmtiles", get(handle_pmtiles))
        .route("/fonts/{fontstack}/{range}", get(handle_font_glyphs))
        .route("/sprites/{file}", get(handle_sprite))
        .route_layer(middleware::from_fn(session::mark_safe_reads))
}

async fn handle_pmtiles(
    State(app): State<App>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> ApiResult {
    let scope = authorize_basemap(&app, &uri, &headers, &extensions).await?;
    let store = basemap_store(&app)?;
    let key = &app.settings().map_tiles().pmtiles_key;
    serve_asset(
        store,
        key,
        "application/vnd.pmtiles",
        RequireRange::Required,
        scope,
        &method,
        &headers,
    )
    .await
}

async fn handle_font_glyphs(
    State(app): State<App>,
    Path((fontstack, range)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> ApiResult {
    let scope = authorize_basemap(&app, &uri, &headers, &extensions).await?;
    let store = basemap_store(&app)?;
    if !is_valid_fontstack(&fontstack) || !is_valid_glyph_range(&range) {
        return Err(AppError::not_found("basemap font"));
    }
    let key = format!("fonts/{fontstack}/{range}");
    serve_asset(
        store,
        &key,
        "application/x-protobuf",
        RequireRange::Optional,
        scope,
        &method,
        &headers,
    )
    .await
}

async fn handle_sprite(
    State(app): State<App>,
    Path(file): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> ApiResult {
    let scope = authorize_basemap(&app, &uri, &headers, &extensions).await?;
    let store = basemap_store(&app)?;
    let Some(content_type) = sprite_content_type(&file) else {
        return Err(AppError::not_found("basemap sprite"));
    };
    let key = format!("sprites/{file}");
    serve_asset(
        store,
        &key,
        content_type,
        RequireRange::Optional,
        scope,
        &method,
        &headers,
    )
    .await
}

/// Whether `GET` requires a bounded `Range` header (always true for `.pmtiles`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequireRange {
    Required,
    Optional,
}

async fn serve_asset(
    store: &BasemapStore,
    key: &str,
    content_type: &'static str,
    require_range: RequireRange,
    scope: CacheScope,
    method: &Method,
    request_headers: &HeaderMap,
) -> ApiResult {
    let meta = store
        .head(key)
        .await
        .map_err(map_storage_error)?
        .ok_or_else(|| AppError::not_found("basemap asset"))?;

    if !if_match_allows(request_headers, &meta.etag) {
        return Err(AppError::precondition_failed(
            "the basemap asset changed since the requested ETag",
        )
        .with_header("If-Match"));
    }

    let mut headers = common_headers(&meta, scope)?;
    if if_none_match_matches(request_headers, &meta.etag) {
        return Ok((StatusCode::NOT_MODIFIED, headers, Body::empty()).into_response());
    }
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));

    if *method == Method::HEAD {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(meta.size));
        return Ok((StatusCode::OK, headers, Body::empty()).into_response());
    }

    let range_header = request_headers.get(RANGE);
    match (range_header, require_range) {
        (None, RequireRange::Required) => range_refused(
            meta.size,
            "pmtiles requires a bounded Range: bytes=start-end request (at most 4 MiB)",
        ),
        (None, RequireRange::Optional) => {
            if meta.size > MAX_ASSET_BYTES {
                return range_refused(
                    meta.size,
                    "basemap asset exceeds the 4 MiB single-request limit; send a bounded Range",
                );
            }
            let opened = open_verified(store, key, None, meta.size).await?;
            headers.insert(CONTENT_LENGTH, HeaderValue::from(meta.size));
            Ok((StatusCode::OK, headers, Body::from_stream(opened.stream)).into_response())
        }
        (Some(raw), _) => {
            let Ok(text) = raw.to_str() else {
                return range_refused(meta.size, "the Range header is not valid ASCII");
            };
            match parse_bounded_range(text, meta.size, MAX_RANGE_BYTES) {
                BoundedRange::Satisfiable { start, end } => {
                    let opened = open_verified(store, key, Some(start..end + 1), meta.size).await?;
                    let length = end - start + 1;
                    headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
                    headers.insert(
                        CONTENT_RANGE,
                        header_value(&format!("bytes {start}-{end}/{}", meta.size))?,
                    );
                    Ok((
                        StatusCode::PARTIAL_CONTENT,
                        headers,
                        Body::from_stream(opened.stream),
                    )
                        .into_response())
                }
                BoundedRange::Oversized => range_refused(
                    meta.size,
                    "requested byte range exceeds the 4 MiB (4194304 bytes) maximum slice size",
                ),
                BoundedRange::OutOfBounds => range_refused(
                    meta.size,
                    "requested byte range is outside the basemap asset",
                ),
                BoundedRange::Invalid => range_refused(
                    meta.size,
                    "Range header must specify a single bounded bytes=start-end slice",
                ),
            }
        }
    }
}

async fn open_verified(
    store: &BasemapStore,
    key: &str,
    range: Option<std::ops::Range<u64>>,
    expected_size: u64,
) -> Result<crate::storage::OpenedFile, AppError> {
    let opened = store.open(key, range).await.map_err(map_storage_error)?;
    if opened.size != expected_size {
        return Err(AppError::precondition_failed(
            "the basemap asset changed while serving the request",
        ));
    }
    Ok(opened)
}

fn basemap_store(app: &App) -> Result<&BasemapStore, AppError> {
    app.basemap()
        .ok_or_else(|| AppError::not_found("basemap asset"))
}

/// Enforces `map_tiles_public`, active session (`org_wall`), or valid Board/Trip public
/// link read token (never exposing basemap access via `Diary` containers).
async fn authorize_basemap(
    app: &App,
    uri: &Uri,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> Result<CacheScope, AppError> {
    if app.settings().map_tiles().public {
        return Ok(CacheScope::Public);
    }
    if optional_session_of(app, headers, extensions)
        .await?
        .is_some()
    {
        return Ok(CacheScope::Private);
    }
    let query = parse_query_map(uri.query());
    let share = query
        .get("share")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let token = query
        .get("readToken")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !share.is_empty() && !token.is_empty() {
        let address = extensions
            .get::<ClientAddress>()
            .and_then(|client| client.0);
        app.shared_reads().admit(address)?;
        let shared = session::reading(app, extensions)
            .enter_shared_container(share, token)
            .await?;
        if let Some(scoped) = shared
            && (scoped.kinds().holds(ContainerKind::Board)
                || scoped.kinds().holds(ContainerKind::Trip))
        {
            return Ok(CacheScope::Private);
        }
        app.shared_reads().failed(address);
    }
    Err(AppError::unauthorized("authentication required"))
}

fn common_headers(meta: &BasemapMeta, scope: CacheScope) -> Result<HeaderMap, AppError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(ETAG, header_value(&meta.etag)?);
    headers.insert(CACHE_CONTROL, scope.header_value());
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(headers)
}

fn range_refused(size: u64, detail: &str) -> ApiResult {
    let mut response = AppError::range_not_satisfiable(detail)
        .with_header("Range")
        .into_response();
    let headers = response.headers_mut();
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(CONTENT_RANGE, header_value(&format!("bytes */{size}"))?);
    Ok(response)
}

/// Parses a single explicit `Range: bytes=start-end` header bounded by `max_bytes`.
fn parse_bounded_range(header: &str, size: u64, max_bytes: u64) -> BoundedRange {
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return BoundedRange::Invalid;
    };
    let spec = spec.trim();
    if spec.is_empty() || spec.contains(',') {
        return BoundedRange::Invalid;
    }
    let Some((start_raw, end_raw)) = spec.split_once('-') else {
        return BoundedRange::Invalid;
    };
    // Require both explicit start and explicit end: suffix (`bytes=-N`) and open-ended
    // (`bytes=0-`) ranges are refused so multi-GB archives cannot be streamed unboundedly.
    if start_raw.is_empty() || end_raw.is_empty() {
        return BoundedRange::Invalid;
    }
    let (Ok(start), Ok(raw_end)) = (start_raw.parse::<u64>(), end_raw.parse::<u64>()) else {
        return BoundedRange::Invalid;
    };
    if raw_end < start {
        return BoundedRange::Invalid;
    }
    let Some(requested_len) = raw_end.checked_sub(start).and_then(|d| d.checked_add(1)) else {
        return BoundedRange::Oversized;
    };
    if requested_len > max_bytes {
        return BoundedRange::Oversized;
    }
    if size == 0 || start >= size {
        return BoundedRange::OutOfBounds;
    }
    let end = raw_end.min(size - 1);
    BoundedRange::Satisfiable { start, end }
}

/// Evaluates an optional `If-Match` precondition header against `current_etag` (RFC 9110 §13.1.1).
fn if_match_allows(headers: &HeaderMap, current_etag: &str) -> bool {
    let mut values = headers.get_all(IF_MATCH).iter();
    let Some(first) = values.next() else {
        return true;
    };
    std::iter::once(first)
        .chain(values)
        .filter_map(|v| v.to_str().ok())
        .any(|list| {
            let trimmed = list.trim();
            trimmed == "*"
                || trimmed
                    .split(',')
                    .map(str::trim)
                    .any(|tag| tag == current_etag)
        })
}

fn is_valid_fontstack(fontstack: &str) -> bool {
    !fontstack.is_empty()
        && fontstack.len() <= MAX_FONTSTACK_LEN
        && fontstack.trim() == fontstack
        && !fontstack.contains("..")
        && fontstack
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_' | b',' | b'.'))
}

fn is_valid_glyph_range(range: &str) -> bool {
    let Some(stem) = range.strip_suffix(".pbf") else {
        return false;
    };
    let Some((start, end)) = stem.split_once('-') else {
        return false;
    };
    if start.is_empty()
        || end.is_empty()
        || start.len() > 7
        || end.len() > 7
        || !start.bytes().all(|b| b.is_ascii_digit())
        || !end.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    matches!((start.parse::<u32>(), end.parse::<u32>()), (Ok(a), Ok(b)) if a <= b)
}

fn sprite_content_type(file: &str) -> Option<&'static str> {
    let (stem, content_type) = if let Some(stem) = file.strip_suffix(".json") {
        (stem, "application/json; charset=utf-8")
    } else {
        let stem = file.strip_suffix(".png")?;
        (stem, "image/png")
    };
    let base = stem.strip_suffix("@2x").unwrap_or(stem);
    let valid = !base.is_empty()
        && base.len() <= 64
        && base
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'));
    valid.then_some(content_type)
}

fn map_storage_error(error: StorageError) -> AppError {
    match error {
        StorageError::NotFound(_) | StorageError::InvalidPath(_) => {
            AppError::not_found("basemap asset")
        }
        other => other.into(),
    }
}

fn header_value(text: &str) -> Result<HeaderValue, AppError> {
    HeaderValue::from_str(text)
        .map_err(|error| AppError::internal(format_args!("{text:?} is no header value: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_range_enforces_4_mib_cap_and_clamps_small_archives() {
        let check = |h, sz| parse_bounded_range(h, sz, MAX_RANGE_BYTES);
        assert_eq!(
            check("bytes=0-16383", 4096),
            BoundedRange::Satisfiable {
                start: 0,
                end: 4095
            }
        );
        assert_eq!(
            check("bytes=0-4194303", 10_000_000),
            BoundedRange::Satisfiable {
                start: 0,
                end: 4_194_303
            }
        );
        assert_eq!(check("bytes=0-4194304", 4096), BoundedRange::Oversized);
        for invalid in ["bytes=0-", "bytes=-512", "bytes=0-10, 20-30", "bytes=50-10"] {
            assert_eq!(check(invalid, 4096), BoundedRange::Invalid, "{invalid}");
        }
        assert_eq!(check("bytes=4096-4100", 4096), BoundedRange::OutOfBounds);
    }

    #[test]
    fn glyph_and_sprite_path_validators_reject_traversal() {
        assert!(is_valid_fontstack("Noto Sans Regular"));
        assert!(is_valid_fontstack("Noto Sans Medium,Noto Sans Regular"));
        assert!(!is_valid_fontstack("../etc") && !is_valid_fontstack(""));
        assert!(is_valid_glyph_range("0-255.pbf") && is_valid_glyph_range("44032-44287.pbf"));
        assert!(!is_valid_glyph_range("255-0.pbf") && !is_valid_glyph_range("../0-255.pbf"));
        assert_eq!(sprite_content_type("light@2x.png"), Some("image/png"));
        assert_eq!(
            sprite_content_type("dark.json"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(sprite_content_type("../light.json"), None);
        assert_eq!(sprite_content_type("light.svg"), None);
    }
}
