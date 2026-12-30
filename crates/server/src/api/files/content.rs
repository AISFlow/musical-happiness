//! The bytes of a stored file as an answer: the download headers, a conditional request
//! and a range of bytes (RFC 9110 §13 and §14).

use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_MATCH,
    IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, IF_UNMODIFIED_SINCE, LAST_MODIFIED, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::CleanFilename;
use sha2::{Digest as _, Sha256};

use super::super::ApiResult;
use super::super::disposition::{Disposition, content_disposition};
use super::super::etag::{self, if_match_matches, if_none_match_matches};
use super::FileRequest;
use super::read_stored;
use crate::app::App;
use crate::error::AppError;

/// Serves a file's contents with the download headers, answering a range request and a
/// conditional one (RFC 9110 §14 and §13), and a `HEAD` from `size` alone.
pub(super) async fn serve_content(
    app: &App,
    name: &CleanFilename,
    path: &str,
    size: u64,
    created_at: i64,
    asked: FileRequest<'_>,
) -> ApiResult {
    let request_headers = asked.headers;
    let modtime = millis_to_system_time(created_at);
    let etag = strong_etag(path);
    let mut headers = base_headers(name, modtime, &etag)?;

    if evaluate_preconditions(request_headers, &etag, modtime)? == Preconditions::NotModified {
        headers.remove(CONTENT_TYPE);
        return Ok((StatusCode::NOT_MODIFIED, headers, Body::empty()).into_response());
    }

    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));

    if *asked.method == Method::HEAD {
        // The headers of a GET of the whole file, without its bytes (RFC 9110 §9.3.2):
        // a range is defined for a GET alone (§14.2), so `Range` is not read.
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return Ok((StatusCode::OK, headers, Body::empty()).into_response());
    }

    let range_header = request_headers
        .get(RANGE)
        .and_then(|value| value.to_str().ok())
        .filter(|_| if_range_allows_range(request_headers, &etag, modtime));
    match range_header.map(|header| parse_range(header, size)) {
        None | Some(RangeResult::Full) => {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
            let body = if size == 0 {
                Body::empty()
            } else {
                Body::from_stream(read_stored(app, path, None, size).await?)
            };
            Ok((StatusCode::OK, headers, body).into_response())
        }
        Some(RangeResult::Satisfiable { start, end }) => {
            let stream = read_stored(app, path, Some(start..end + 1), size).await?;
            let length = end - start + 1;
            headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
            headers.insert(
                CONTENT_RANGE,
                header_value(&format!("bytes {start}-{end}/{size}"))?,
            );
            Ok((
                StatusCode::PARTIAL_CONTENT,
                headers,
                Body::from_stream(stream),
            )
                .into_response())
        }
        Some(RangeResult::NotSatisfiable) => {
            let mut response = range_error("the range is not in the file").into_response();
            // What the range could have been: the length of the file.
            response
                .headers_mut()
                .insert(CONTENT_RANGE, header_value(&format!("bytes */{size}"))?);
            Ok(response)
        }
        Some(RangeResult::Invalid) => Err(range_error("the Range header is no range of bytes")),
    }
}

/// What the preconditions of a request leave to be answered with, where none failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Preconditions {
    /// The file, or the range of it that was asked for.
    Met,
    /// `304 Not Modified`: whoever asks has the file as it is.
    NotModified,
}

/// Evaluates the preconditions of a `GET` or `HEAD` in the order of RFC 9110 §13.2.2:
/// `If-Match`, or only without one `If-Unmodified-Since`; and then `If-None-Match`, or
/// only without one `If-Modified-Since`.
///
/// # Errors
///
/// 412, naming the header, if the file is not one the request's `If-Match` names, or was
/// written after its `If-Unmodified-Since`.
fn evaluate_preconditions(
    headers: &HeaderMap,
    etag: &str,
    modtime: SystemTime,
) -> Result<Preconditions, AppError> {
    if headers.contains_key(IF_MATCH) {
        if !if_match_matches(headers, etag) {
            return Err(AppError::precondition_failed(
                "the file is not the one the If-Match of the request names",
            )
            .with_header("If-Match"));
        }
    } else if let Some(since) = http_date(headers, &IF_UNMODIFIED_SINCE)
        && modtime_after(modtime, since)
    {
        return Err(AppError::precondition_failed(
            "the file is newer than the If-Unmodified-Since of the request",
        )
        .with_header("If-Unmodified-Since"));
    }
    if if_none_match_matches(headers, etag) || not_modified(headers, modtime) {
        return Ok(Preconditions::NotModified);
    }
    Ok(Preconditions::Met)
}

/// The 416 for a `Range` the file cannot be served by.
fn range_error(message: &str) -> AppError {
    AppError::range_not_satisfiable(message).with_header("Range")
}

/// The headers every download carries before range and conditional handling: the file
/// is offered as bytes to save (`application/octet-stream`) under `name`.
fn base_headers(
    name: &CleanFilename,
    modtime: SystemTime,
    etag: &str,
) -> Result<HeaderMap, AppError> {
    let (disposition, saved_as) = content_disposition(Disposition::Attachment, name)?;
    let mut headers = HeaderMap::new();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(disposition, saved_as);
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    // A file can be asked for with a plain link or an image tag, so a browser may open
    // it as a document of this origin. `sandbox` takes that document's scripts and its
    // origin away: an uploaded SVG or HTML file cannot act as the user.
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("sandbox; frame-ancestors 'none'"),
    );
    headers.insert(ETAG, header_value(etag)?);
    headers.insert(
        LAST_MODIFIED,
        header_value(&httpdate::fmt_http_date(modtime))?,
    );
    Ok(headers)
}

/// The result of parsing a `Range` header against a file of a given size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RangeResult {
    /// Serve the whole file (no byte range, or more than one range).
    Full,
    /// Serve bytes `start..=end`.
    Satisfiable { start: u64, end: u64 },
    /// A well-formed range that lies outside the file: 416 with a `Content-Range`.
    NotSatisfiable,
    /// A malformed range header: 416 without a `Content-Range`.
    Invalid,
}

/// Parses a `Range` header for a file of `size` bytes. Only a single byte range is
/// served; requests naming more than one range receive the whole file.
pub(super) fn parse_range(header: &str, size: u64) -> RangeResult {
    let Some(set) = header.strip_prefix("bytes=") else {
        return RangeResult::Invalid;
    };
    let specs: Vec<&str> = set
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if specs.is_empty() {
        return RangeResult::Invalid;
    }
    if specs.len() > 1 {
        return RangeResult::Full;
    }
    // An empty file has no byte a range could name; serve the whole (empty) file rather
    // than 416 because some clients send a Range header on every download request.
    if size == 0 {
        return RangeResult::Full;
    }

    let spec = specs[0];
    let Some((start_text, end_text)) = spec.split_once('-') else {
        return RangeResult::Invalid;
    };

    if start_text.is_empty() {
        // A suffix range: the last N bytes.
        let Ok(suffix) = end_text.parse::<u64>() else {
            return RangeResult::Invalid;
        };
        if suffix == 0 {
            return RangeResult::NotSatisfiable;
        }
        let start = size.saturating_sub(suffix);
        return satisfiable(start, size - 1, size);
    }

    let Ok(start) = start_text.parse::<u64>() else {
        return RangeResult::Invalid;
    };
    if start >= size {
        return RangeResult::NotSatisfiable;
    }
    let end = if end_text.is_empty() {
        size - 1
    } else {
        match end_text.parse::<u64>() {
            Ok(end) => end.min(size - 1),
            Err(_) => return RangeResult::Invalid,
        }
    };
    if end < start {
        return RangeResult::Invalid;
    }
    satisfiable(start, end, size)
}

/// A satisfiable range, guarding against an empty file.
fn satisfiable(start: u64, end: u64, size: u64) -> RangeResult {
    if size == 0 {
        RangeResult::NotSatisfiable
    } else {
        RangeResult::Satisfiable { start, end }
    }
}

/// Converts a Unix timestamp in milliseconds to a [`SystemTime`], clamping negative or
/// out-of-range values to [`SystemTime::UNIX_EPOCH`].
fn millis_to_system_time(created_at: i64) -> SystemTime {
    u64::try_from(created_at)
        .ok()
        .and_then(|millis| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(millis)))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Builds a strong quoted `ETag` from the SHA-256 digest of the immutable storage `path`
/// without exposing the raw path itself.
fn strong_etag(path: &str) -> String {
    etag::quoted(&Sha256::digest(path.as_bytes()))
}

/// Whether `If-Range` (RFC 9110 §13.1.5) permits honouring `Range`: true when absent,
/// when a strong `ETag` matches exactly, or when an HTTP-date matches `modtime` to the
/// second. Weak `ETag` values or mismatches cause the full representation to be sent.
fn if_range_allows_range(headers: &HeaderMap, current_etag: &str, modtime: SystemTime) -> bool {
    let mut values = headers.get_all(IF_RANGE).iter();
    let Some(first) = values.next() else {
        return true;
    };
    if values.next().is_some() {
        return false;
    }
    let Ok(value) = first.to_str() else {
        return false;
    };
    let trimmed = value.trim();
    if trimmed.starts_with('"') {
        return trimmed == current_etag;
    }
    httpdate::parse_http_date(trimmed)
        .is_ok_and(|date| truncate_to_seconds(modtime) == truncate_to_seconds(date))
}

/// Whether the file counts as not modified since the request's `If-Modified-Since`.
fn not_modified(headers: &HeaderMap, modtime: SystemTime) -> bool {
    if headers.contains_key(IF_NONE_MATCH) {
        return false;
    }
    match http_date(headers, &IF_MODIFIED_SINCE) {
        Some(since) => !modtime_after(modtime, since),
        None => false,
    }
}

/// Parses an HTTP-date request header.
fn http_date(headers: &HeaderMap, name: &axum::http::HeaderName) -> Option<SystemTime> {
    let text = headers.get(name)?.to_str().ok()?;
    httpdate::parse_http_date(text).ok()
}

/// Whether `modtime`, truncated to seconds, is strictly after `other`.
fn modtime_after(modtime: SystemTime, other: SystemTime) -> bool {
    truncate_to_seconds(modtime) > truncate_to_seconds(other)
}

/// Truncates a time to whole seconds since the epoch, as HTTP-date comparisons do.
fn truncate_to_seconds(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// A header value of `text`; an internal error for text that is none, rather than a
/// header sent empty.
fn header_value(text: &str) -> Result<HeaderValue, AppError> {
    HeaderValue::from_str(text)
        .map_err(|error| AppError::internal(format_args!("{text:?} is no header value: {error}")))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderName;

    use super::*;
    use crate::error_response::ReportedError;

    /// The tag of the file, and another one.
    const NOW: &str = "\"now\"";
    const OLD: &str = "\"old\"";
    /// The second the file was written in, and the days around it.
    const WRITTEN: &str = "Wed, 30 Dec 2026 05:00:00 GMT";
    const BEFORE: &str = "Tue, 29 Dec 2026 05:00:00 GMT";
    const AFTER: &str = "Thu, 31 Dec 2026 05:00:00 GMT";

    /// What a request with the headers `asked` is told of the file: the preconditions as
    /// they were met, or the status of the refusal and the header it names.
    fn told(asked: &[(HeaderName, &[u8])]) -> Result<Preconditions, (u16, String)> {
        let mut headers = HeaderMap::new();
        for (name, value) in asked {
            let value = HeaderValue::from_bytes(value).expect("a header value");
            headers.append(name, value);
        }
        // Not the start of a second: a date of HTTP has no parts of one.
        let modtime =
            httpdate::parse_http_date(WRITTEN).expect("a date") + Duration::from_millis(7);
        evaluate_preconditions(&headers, NOW, modtime).map_err(|error| {
            let status = error.status();
            let response = error.into_response();
            let ReportedError(problem) = response.extensions().get().expect("the problem");
            let errors = serde_json::to_value(&problem.errors).expect("the errors as JSON");
            let header = errors[0]["header"].as_str().expect("the header refused");
            (status, header.to_owned())
        })
    }

    fn failed(header: &str) -> Result<Preconditions, (u16, String)> {
        Err((412, header.to_owned()))
    }

    #[test]
    fn if_match_lets_through_who_names_the_file_as_it_is() {
        assert_eq!(told(&[]), Ok(Preconditions::Met), "no condition");
        let long_list = format!("{OLD}, \"a,b\", W/{OLD} ,, {NOW}");
        for value in [NOW, "*", " * ", &long_list] {
            let met = told(&[(IF_MATCH, value.as_bytes())]);
            assert_eq!(met, Ok(Preconditions::Met), "{value}");
        }
        let two_fields = [(IF_MATCH, OLD.as_bytes()), (IF_MATCH, NOW.as_bytes())];
        assert_eq!(told(&two_fields), Ok(Preconditions::Met), "two fields");
        let beside_obs_text = [(IF_MATCH, b"\"\xff\", \"now\"".as_slice())];
        assert_eq!(told(&beside_obs_text), Ok(Preconditions::Met), "obs-text");
    }

    /// The comparison is a strong one: the file's own tag marked weak names nothing. A
    /// header with no tag in it names nothing either, and is no missing header.
    #[test]
    fn if_match_refuses_any_other_tag_a_weak_one_and_none() {
        let weak = format!("W/{NOW}");
        let weak_in_a_list = format!("{OLD}, {weak}");
        let inside_a_tag = "\"x, \"now\"";
        for value in [
            OLD,
            &weak,
            &weak_in_a_list,
            "",
            "now",
            "\"now",
            inside_a_tag,
            "\"NOW\"",
            "\"*\"",
        ] {
            let refused = told(&[(IF_MATCH, value.as_bytes())]);
            assert_eq!(refused, failed("If-Match"), "{value:?}");
        }
    }

    #[test]
    fn if_unmodified_since_is_asked_only_without_an_if_match() {
        let since = |date: &'static str| (IF_UNMODIFIED_SINCE, date.as_bytes());
        assert_eq!(told(&[since(BEFORE)]), failed("If-Unmodified-Since"));
        for date in [WRITTEN, AFTER, "yesterday"] {
            assert_eq!(told(&[since(date)]), Ok(Preconditions::Met), "{date}");
        }
        let matched = [(IF_MATCH, NOW.as_bytes()), since(BEFORE)];
        assert_eq!(told(&matched), Ok(Preconditions::Met), "the tag decides");
        for other in [OLD, "no tag"] {
            let unmatched = [since(AFTER), (IF_MATCH, other.as_bytes())];
            assert_eq!(told(&unmatched), failed("If-Match"), "{other}");
        }
    }

    /// 412 comes before 304: a reader who has the file as it is, and asked for another,
    /// is refused; and is told of no change once the first condition is met.
    #[test]
    fn what_the_reader_has_is_looked_at_once_the_first_condition_is_met() {
        let has = (IF_NONE_MATCH, NOW.as_bytes());
        let read_after = (IF_MODIFIED_SINCE, AFTER.as_bytes());
        let not_modified = Ok(Preconditions::NotModified);
        for (first, then) in [
            ((IF_MATCH, OLD.as_bytes()), failed("If-Match")),
            ((IF_MATCH, NOW.as_bytes()), not_modified.clone()),
            (
                (IF_UNMODIFIED_SINCE, BEFORE.as_bytes()),
                failed("If-Unmodified-Since"),
            ),
            (
                (IF_UNMODIFIED_SINCE, AFTER.as_bytes()),
                not_modified.clone(),
            ),
        ] {
            for condition in [&has, &read_after] {
                let asked = [condition.clone(), first.clone()];
                assert_eq!(told(&asked), then, "{asked:?}");
            }
        }
        // Compared weakly there, and the date not looked at beside a tag.
        let weak = format!("W/{NOW}");
        assert_eq!(told(&[(IF_NONE_MATCH, weak.as_bytes())]), not_modified);
        let has_another = [(IF_NONE_MATCH, OLD.as_bytes()), read_after];
        assert_eq!(told(&has_another), Ok(Preconditions::Met));
    }
}
