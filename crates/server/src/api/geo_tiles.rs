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
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_RANGE,
    RANGE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use fvoci_model::ContainerKind;

use super::ApiResult;
use super::etag::{if_match_allows, if_none_match_matches};
use super::query::parse_query_map;
use super::session::{self, optional_session_of};
use crate::app::App;
use crate::client_address::ClientAddress;
use crate::error::AppError;
use crate::storage::{BasemapMeta, BasemapStore, OpenedBasemap, StorageError};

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

struct Asset<'a> {
    key: &'a str,
    content_type: &'static str,
    require_range: RequireRange,
}

async fn handle_pmtiles(State(app): State<App>, parts: Parts) -> ApiResult {
    let (store, scope) = authorized_basemap(&app, &parts).await?;
    let spec = Asset {
        key: &app.settings().map_tiles().pmtiles_key,
        content_type: "application/vnd.pmtiles",
        require_range: RequireRange::Required,
    };
    serve_asset(store, spec, scope, &parts).await
}

async fn handle_font_glyphs(
    State(app): State<App>,
    Path((fontstack, range)): Path<(String, String)>,
    parts: Parts,
) -> ApiResult {
    let (store, scope) = authorized_basemap(&app, &parts).await?;
    if !is_valid_fontstack(&fontstack) || !is_valid_glyph_range(&range) {
        return Err(AppError::not_found("basemap font"));
    }
    let key = format!("fonts/{fontstack}/{range}");
    let spec = Asset {
        key: &key,
        content_type: "application/x-protobuf",
        require_range: RequireRange::Optional,
    };
    serve_asset(store, spec, scope, &parts).await
}

async fn handle_sprite(
    State(app): State<App>,
    Path(file): Path<String>,
    parts: Parts,
) -> ApiResult {
    let (store, scope) = authorized_basemap(&app, &parts).await?;
    let Some(content_type) = sprite_content_type(&file) else {
        return Err(AppError::not_found("basemap sprite"));
    };
    let key = format!("sprites/{file}");
    let spec = Asset {
        key: &key,
        content_type,
        require_range: RequireRange::Optional,
    };
    serve_asset(store, spec, scope, &parts).await
}

/// Whether `GET` requires a bounded `Range` header (always true for `.pmtiles`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequireRange {
    Required,
    Optional,
}

async fn serve_asset(
    store: &BasemapStore,
    spec: Asset<'_>,
    scope: CacheScope,
    parts: &Parts,
) -> ApiResult {
    let request_headers = &parts.headers;
    let meta = store
        .head(spec.key)
        .await
        .map_err(map_storage_error)?
        .ok_or_else(|| AppError::not_found("basemap asset"))?;

    check_if_match(request_headers, &meta)?;
    let mut headers = common_headers(&meta, scope)?;
    if if_none_match_matches(request_headers, &meta.etag) {
        return Ok((StatusCode::NOT_MODIFIED, headers, Body::empty()).into_response());
    }
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(spec.content_type));

    if parts.method == Method::HEAD {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(meta.size));
        return Ok((StatusCode::OK, headers, Body::empty()).into_response());
    }

    let range_header = if_range_allows_range(request_headers, &meta.etag)
        .then(|| request_headers.get(RANGE))
        .flatten();
    match (range_header, spec.require_range) {
        (None, RequireRange::Required) => range_refused(
            meta.size,
            "pmtiles requires a bounded Range: bytes=start-end request",
            Some(MAX_RANGE_BYTES),
        ),
        (None, RequireRange::Optional) => {
            if meta.size > MAX_ASSET_BYTES {
                return range_refused(
                    meta.size,
                    "basemap asset exceeds the single-request size limit; send a bounded Range",
                    Some(MAX_ASSET_BYTES),
                );
            }
            let opened = open_verified(store, spec.key, None, &meta).await?;
            headers.insert(CONTENT_LENGTH, HeaderValue::from(meta.size));
            Ok((StatusCode::OK, headers, Body::from_stream(opened.stream)).into_response())
        }
        (Some(raw), _) => {
            let Ok(text) = raw.to_str() else {
                return range_refused(meta.size, "the Range header is not valid ASCII", None);
            };
            match parse_bounded_range(text, meta.size, MAX_RANGE_BYTES) {
                BoundedRange::Satisfiable { start, end } => {
                    let opened =
                        open_verified(store, spec.key, Some(start..end + 1), &meta).await?;
                    headers.insert(CONTENT_LENGTH, HeaderValue::from(end - start + 1));
                    let content_range =
                        header_value(&format!("bytes {start}-{end}/{}", meta.size))?;
                    headers.insert(CONTENT_RANGE, content_range);
                    let body = Body::from_stream(opened.stream);
                    Ok((StatusCode::PARTIAL_CONTENT, headers, body).into_response())
                }
                BoundedRange::Oversized => range_refused(
                    meta.size,
                    "requested byte range exceeds the maximum slice size",
                    Some(MAX_RANGE_BYTES),
                ),
                BoundedRange::OutOfBounds => range_refused(
                    meta.size,
                    "requested byte range is outside the basemap asset",
                    None,
                ),
                BoundedRange::Invalid => range_refused(
                    meta.size,
                    "Range header must specify a single bounded bytes=start-end slice",
                    None,
                ),
            }
        }
    }
}

async fn open_verified(
    store: &BasemapStore,
    key: &str,
    range: Option<std::ops::Range<u64>>,
    expected: &BasemapMeta,
) -> Result<OpenedBasemap, AppError> {
    let opened = store
        .open(key, range, expected.raw_etag.as_deref())
        .await
        .map_err(map_storage_error)?;
    if opened.meta.size != expected.size || opened.meta.etag != expected.etag {
        return Err(AppError::precondition_failed(
            "the basemap asset changed while serving the request",
        ));
    }
    Ok(opened)
}

async fn authorized_basemap<'a>(
    app: &'a App,
    parts: &Parts,
) -> Result<(&'a BasemapStore, CacheScope), AppError> {
    let scope = authorize_basemap(app, parts).await?;
    let store = app
        .basemap()
        .ok_or_else(|| AppError::not_found("basemap asset"))?;
    Ok((store, scope))
}

/// Enforces `map_tiles_public`, active session (`org_wall`), or valid Board/Trip public
/// link read token (never exposing basemap access via `Diary` containers).
async fn authorize_basemap(app: &App, parts: &Parts) -> Result<CacheScope, AppError> {
    if app.settings().map_tiles().public {
        return Ok(CacheScope::Public);
    }
    if optional_session_of(app, &parts.headers, &parts.extensions)
        .await?
        .is_some()
    {
        return Ok(CacheScope::Private);
    }
    let query = parse_query_map(parts.uri.query());
    let param = |key| query.get(key).map_or_default(String::as_str);
    let (share, token) = (param("share"), param("readToken"));
    if !share.is_empty() && !token.is_empty() {
        let address = parts.extensions.get::<ClientAddress>().and_then(|c| c.0);
        app.shared_reads().admit(address)?;
        let shared = session::reading(app, &parts.extensions)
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

fn range_refused(size: u64, detail: &str, limit: Option<u64>) -> ApiResult {
    let mut error = AppError::range_not_satisfiable(detail).with_header("Range");
    if let Some(limit) = limit {
        error = error.with_limit(limit);
    }
    let mut response = error.into_response();
    let headers = response.headers_mut();
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(CONTENT_RANGE, header_value(&format!("bytes */{size}"))?);
    Ok(response)
}

/// Parses a single explicit `Range: bytes=start-end` header bounded by `max_bytes`.
fn parse_bounded_range(header: &str, size: u64, max_bytes: u64) -> BoundedRange {
    let Some(spec) = header.trim().strip_prefix("bytes=").map(str::trim) else {
        return BoundedRange::Invalid;
    };
    // Require explicit start and end; suffix (`bytes=-N`), open-ended (`bytes=0-`), and
    // multi-range requests are refused so multi-GB archives cannot be streamed unboundedly.
    let Some((start_raw, end_raw)) = (!spec.contains(','))
        .then(|| spec.split_once('-'))
        .flatten()
    else {
        return BoundedRange::Invalid;
    };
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
    BoundedRange::Satisfiable {
        start,
        end: raw_end.min(size - 1),
    }
}

/// Evaluates an optional `If-Range` header using strong `ETag` comparison (RFC 9110 §13.1.5).
///
/// Returns `true` when `Range` may be honored (absent `If-Range`, or a single exact strong
/// `ETag` matching `current_etag`); returns `false` when `Range` must be ignored.
fn if_range_allows_range(headers: &HeaderMap, current_etag: &str) -> bool {
    let mut values = headers.get_all(IF_RANGE).iter();
    let Some(first) = values.next() else {
        return true;
    };
    if values.next().is_some() {
        return false;
    }
    first.as_bytes().trim_ascii() == current_etag.as_bytes()
}

/// Refuses a request whose `If-Match` does not name the asset as it is (RFC 9110 §13.1.1).
fn check_if_match(headers: &HeaderMap, meta: &BasemapMeta) -> Result<(), AppError> {
    if if_match_allows(headers, &meta.etag) {
        return Ok(());
    }
    Err(
        AppError::precondition_failed("the basemap asset changed since the requested ETag")
            .with_header("If-Match"),
    )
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
    let Some((start, end)) = range.strip_suffix(".pbf").and_then(|s| s.split_once('-')) else {
        return false;
    };
    let ok_num = |s: &str| !s.is_empty() && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit());
    ok_num(start)
        && ok_num(end)
        && matches!((start.parse::<u32>(), end.parse::<u32>()), (Ok(a), Ok(b)) if a <= b)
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
        StorageError::ObjectStore(object_store::Error::Precondition { .. }) => {
            AppError::precondition_failed("the basemap asset changed while serving the request")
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
    use super::super::etag::{IF_MATCH_FIELDS, if_match_headers};
    use super::*;

    #[test]
    fn bounded_range_enforces_4_mib_cap_and_clamps_small_archives() {
        let check = |h, sz| parse_bounded_range(h, sz, MAX_RANGE_BYTES);
        let ok = |start, end| BoundedRange::Satisfiable { start, end };
        assert_eq!(check("bytes=0-16383", 4096), ok(0, 4095));
        assert_eq!(check("bytes=0-4194303", 10_000_000), ok(0, 4_194_303));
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

    #[test]
    fn if_match_refuses_what_does_not_name_the_asset_in_a_well_made_list() {
        let meta = BasemapMeta {
            size: 1,
            etag: "\"abc123\"".to_owned(),
            raw_etag: None,
        };
        assert!(check_if_match(&HeaderMap::new(), &meta).is_ok(), "no field");
        for (field, names) in IF_MATCH_FIELDS {
            let asked = if_match_headers(field, &meta.etag);
            let met = check_if_match(&asked, &meta).map_err(|refused| refused.status());
            assert_eq!(met, if names { Ok(()) } else { Err(412) }, "{field:?}");
        }
    }

    #[test]
    fn if_range_requires_single_exact_strong_etag() {
        let tag = "\"abc123\"";
        assert!(if_range_allows_range(&HeaderMap::new(), tag));
        let check = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(IF_RANGE, HeaderValue::from_str(value).expect("header"));
            }
            if_range_allows_range(&headers, tag)
        };
        assert!(check(&[tag]) && check(&["  \"abc123\"  "]));
        for bad in [
            "\"stale\"",
            "W/\"abc123\"",
            "*",
            "Wed, 21 Oct 2015 07:28:00 GMT",
        ] {
            assert!(!check(&[bad]), "{bad}");
        }
        assert!(!check(&[tag, tag]));
    }
}
