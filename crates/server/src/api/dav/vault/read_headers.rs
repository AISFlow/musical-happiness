//! Caching headers, RFC 9110 read preconditions (`If-Match`, `If-Unmodified-Since`,
//! `If-None-Match`, `If-Modified-Since`, `If-Range`), and byte-range parsing for
//! `/dav/vault/**` `GET` and `HEAD` responses.

use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, ETAG, IF_MATCH, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    IF_RANGE, IF_UNMODIFIED_SINCE, LAST_MODIFIED, VARY,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::EntityTag;

use super::guard::header_has_wildcard;
use crate::api::dav::propfind::millis_to_http_time;
use crate::api::etag::{if_match_allows, if_match_is_any, if_none_match_matches};

/// Adds `Cache-Control: private, no-store` and `Vary: Authorization` so shared browser
/// profiles or private HTTP caches never serve one user's authenticated vault bytes to another.
pub(super) fn add_private_no_store_headers(headers: &mut HeaderMap) {
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert(VARY, HeaderValue::from_static("Authorization"));
}

/// Whether HTTP-date validators (`If-Modified-Since` and HTTP-date `If-Range`) may match
/// this representation, or whether dynamic rendering requires a strong `ETag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DateValidator {
    /// Stored bytes whose `Last-Modified` tracks the exact representation.
    Allowed,
    /// Dynamically rendered representations (e.g. Markdown notes) that require a strong `ETag`.
    StrongEtagOnly,
}

/// Evaluates `If-Match`, `If-Unmodified-Since`, `If-None-Match`, and (when
/// `date_validator == DateValidator::Allowed`) `If-Modified-Since` per RFC 9110 §13.1,
/// returning `(quoted_etag, last_modified)` or an immediate `304`/`412` response carrying
/// `Cache-Control: private, no-store` + `Vary: Authorization`.
pub(super) fn read_preconditions(
    req_headers: &HeaderMap,
    unquoted_etag: &str,
    updated_at: i64,
    date_validator: DateValidator,
) -> Result<(String, String), Response> {
    let quoted_etag = EntityTag::strong(unquoted_etag)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .to_string();
    let modtime = millis_to_http_time(updated_at).to_string();
    if !if_match_allows(req_headers, &quoted_etag) {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    // RFC 9110 §13.1.4: ignore If-Unmodified-Since when If-Match is present.
    if !req_headers.contains_key(IF_MATCH)
        && let Some(since) = req_headers
            .get(IF_UNMODIFIED_SINCE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| httpdate::parse_http_date(s).ok())
        && http_time_secs(updated_at) > system_time_secs(since)
    {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let not_modified = if_none_match_matches(req_headers, &quoted_etag)
        || (date_validator == DateValidator::Allowed
            && !req_headers.contains_key(IF_NONE_MATCH)
            && req_headers
                .get(IF_MODIFIED_SINCE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| httpdate::parse_http_date(s).ok())
                .is_some_and(|since| http_time_secs(updated_at) <= system_time_secs(since)));
    if not_modified {
        let mut h = HeaderMap::new();
        add_private_no_store_headers(&mut h);
        if let Ok(v) = HeaderValue::from_str(&quoted_etag) {
            h.insert(ETAG, v);
        }
        if let Ok(v) = HeaderValue::from_str(&modtime) {
            h.insert(LAST_MODIFIED, v);
        }
        return Err((StatusCode::NOT_MODIFIED, h, Body::empty()).into_response());
    }
    Ok((quoted_etag, modtime))
}

/// Evaluates `If-Match` / `If-None-Match` on an existing collection (`GET`/`HEAD`).
pub(super) fn check_collection_read_preconditions(req_headers: &HeaderMap) -> Result<(), Response> {
    if req_headers.contains_key(IF_MATCH) && !if_match_is_any(req_headers) {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    if req_headers.contains_key(IF_NONE_MATCH) && header_has_wildcard(req_headers, IF_NONE_MATCH) {
        let mut h = HeaderMap::new();
        add_private_no_store_headers(&mut h);
        return Err((StatusCode::NOT_MODIFIED, h, Body::empty()).into_response());
    }
    Ok(())
}

/// Returns `200 OK` empty body for collection `GET`/`HEAD` with private no-store headers.
pub(super) fn empty_collection_response() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    add_private_no_store_headers(&mut headers);
    (StatusCode::OK, headers, Body::empty()).into_response()
}

/// Returns `416 Range Not Satisfiable` with `Content-Range: bytes */{size}`.
pub(super) fn range_unsatisfiable(size: u64) -> Response {
    let mut h = HeaderMap::new();
    add_private_no_store_headers(&mut h);
    if let Ok(cr) = HeaderValue::from_str(&format!("bytes */{size}")) {
        h.insert(CONTENT_RANGE, cr);
    }
    (StatusCode::RANGE_NOT_SATISFIABLE, h, Body::empty()).into_response()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteRange {
    Full,
    Slice { start: u64, end: u64 },
    NotSatisfiable,
    Invalid,
}

pub(super) fn parse_single_range(header: &str, size: u64) -> ByteRange {
    let Some((unit, spec_list)) = header.trim().split_once('=') else {
        return ByteRange::Full;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return ByteRange::Full;
    }
    let specs: Vec<&str> = spec_list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if specs.is_empty() {
        return ByteRange::Invalid;
    }
    if specs.len() > 1 {
        return ByteRange::Full;
    }
    if size == 0 {
        return ByteRange::NotSatisfiable;
    }
    let Some((start_s, end_s)) = specs[0].split_once('-') else {
        return ByteRange::Invalid;
    };
    if start_s.is_empty() {
        let Ok(suffix) = end_s.parse::<u64>() else {
            return ByteRange::Invalid;
        };
        if suffix == 0 {
            return ByteRange::NotSatisfiable;
        }
        return ByteRange::Slice {
            start: size.saturating_sub(suffix),
            end: size - 1,
        };
    }
    let Ok(start) = start_s.parse::<u64>() else {
        return ByteRange::Invalid;
    };
    if start >= size {
        return ByteRange::NotSatisfiable;
    }
    let end = if end_s.is_empty() {
        size - 1
    } else {
        match end_s.parse::<u64>() {
            Ok(e) => e.min(size - 1),
            Err(_) => return ByteRange::Invalid,
        }
    };
    if end < start {
        ByteRange::Invalid
    } else {
        ByteRange::Slice { start, end }
    }
}

/// Evaluates RFC 9110 §13.1.5 `If-Range`: matches strong `ETag` exactly, rejects weak
/// `ETag`, and honors an HTTP-date only when `date_mode == DateValidator::Allowed`, it
/// equals `Last-Modified`, AND `Last-Modified` is strictly before the current second
/// (RFC 9110 §8.8.2.2 strong date criterion).
pub(super) fn if_range_matches(
    headers: &HeaderMap,
    quoted_etag: &str,
    updated_at: i64,
    now_ms: i64,
    date_mode: DateValidator,
) -> bool {
    let mut vals = headers.get_all(IF_RANGE).iter();
    let Some(first) = vals.next() else {
        return true;
    };
    if vals.next().is_some() {
        return false;
    }
    let Ok(raw) = first.to_str() else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        return trimmed == quoted_etag;
    }
    if trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        return false;
    }
    if date_mode == DateValidator::StrongEtagOnly {
        return false;
    }
    let mod_secs = http_time_secs(updated_at);
    let now_secs = http_time_secs(now_ms);
    if now_secs <= mod_secs {
        return false;
    }
    httpdate::parse_http_date(trimmed).is_ok_and(|dt| mod_secs == system_time_secs(dt))
}

fn http_time_secs(ms: i64) -> u64 {
    let ts = jiff::Timestamp::from_millisecond(ms).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    u64::try_from(ts.as_second().max(0)).unwrap_or(0)
}

fn system_time_secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::etag::{IF_MATCH_FIELDS, if_match_headers};

    #[test]
    fn if_match_of_a_read_is_met_by_the_tag_in_a_well_made_list() {
        const FAILED: Result<(), StatusCode> = Err(StatusCode::PRECONDITION_FAILED);
        let read = |headers: &HeaderMap| {
            let answer = read_preconditions(headers, "abc123", 0, DateValidator::Allowed);
            answer.map(|_| ()).map_err(|refused| refused.status())
        };
        assert_eq!(read(&HeaderMap::new()), Ok(()), "no field");
        for (field, names) in IF_MATCH_FIELDS {
            let asked = if_match_headers(field, "\"abc123\"");
            assert_eq!(
                read(&asked),
                if names { Ok(()) } else { FAILED },
                "{field:?}"
            );
            // A collection has no tag to name: a star and nothing else is met.
            let of_collection = check_collection_read_preconditions(&asked);
            let star = if field.trim() == "*" { Ok(()) } else { FAILED };
            assert_eq!(
                of_collection.map_err(|refused| refused.status()),
                star,
                "{field:?}"
            );
        }
    }

    #[test]
    fn if_range_enforces_strong_etag_and_rfc9110_strong_date_criterion() {
        let updated_ms = 1_700_000_000_500_i64;
        let lm = millis_to_http_time(updated_ms).to_string();
        let etag = "\"abc123\"";

        let mut h_etag = HeaderMap::new();
        h_etag.insert(IF_RANGE, HeaderValue::from_static("\"abc123\""));
        assert!(if_range_matches(
            &h_etag,
            etag,
            updated_ms,
            updated_ms,
            DateValidator::StrongEtagOnly
        ));

        let mut h_weak = HeaderMap::new();
        h_weak.insert(IF_RANGE, HeaderValue::from_static("W/\"abc123\""));
        assert!(!if_range_matches(
            &h_weak,
            etag,
            updated_ms,
            updated_ms + 5_000,
            DateValidator::Allowed
        ));

        let mut h_date = HeaderMap::new();
        h_date.insert(IF_RANGE, HeaderValue::from_str(&lm).expect("date header"));
        assert!(
            !if_range_matches(
                &h_date,
                etag,
                updated_ms,
                updated_ms + 400,
                DateValidator::Allowed
            ),
            "same-second HTTP-date is weak per RFC 9110 §8.8.2.2"
        );
        assert!(
            if_range_matches(
                &h_date,
                etag,
                updated_ms,
                updated_ms + 1_000,
                DateValidator::Allowed
            ),
            "older-second matching HTTP-date is strong"
        );
        assert!(
            !if_range_matches(
                &h_date,
                etag,
                updated_ms,
                updated_ms + 5_000,
                DateValidator::StrongEtagOnly
            ),
            "dynamic Markdown note rejects HTTP-date If-Range"
        );
    }
}
