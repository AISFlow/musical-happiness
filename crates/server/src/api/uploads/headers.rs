//! TUS v1.0.0 request/response header parsing and formatting helpers.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::IntoResponse as _;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::Sha256Digest;

use crate::app::{CompletedTusFile, TUS_RESUMABLE};
use crate::error::AppError;

pub(super) const OFFSET_OCTET_STREAM: &str = "application/offset+octet-stream";

pub(crate) const HDR_TUS_RESUMABLE: HeaderName = HeaderName::from_static("tus-resumable");
pub(crate) const HDR_TUS_VERSION: HeaderName = HeaderName::from_static("tus-version");
pub(crate) const HDR_TUS_EXTENSION: HeaderName = HeaderName::from_static("tus-extension");
pub(crate) const HDR_TUS_MAX_SIZE: HeaderName = HeaderName::from_static("tus-max-size");
pub(crate) const HDR_TUS_CHECKSUM_ALGO: HeaderName =
    HeaderName::from_static("tus-checksum-algorithm");
pub(crate) const HDR_UPLOAD_LENGTH: HeaderName = HeaderName::from_static("upload-length");
pub(crate) const HDR_UPLOAD_OFFSET: HeaderName = HeaderName::from_static("upload-offset");
pub(super) const HDR_UPLOAD_METADATA: HeaderName = HeaderName::from_static("upload-metadata");
pub(super) const HDR_UPLOAD_CHECKSUM: HeaderName = HeaderName::from_static("upload-checksum");
pub(crate) const HDR_UPLOAD_EXPIRES: HeaderName = HeaderName::from_static("upload-expires");
pub(super) const HDR_FVOCI_UPLOAD_ID: HeaderName = HeaderName::from_static("fvoci-upload-id");
pub(super) const HDR_FVOCI_FILE_ID: HeaderName = HeaderName::from_static("fvoci-file-id");
pub(super) const HDR_FVOCI_FILE_NAME_B64: HeaderName =
    HeaderName::from_static("fvoci-file-name-base64");

pub(crate) fn check_tus_version(headers: &HeaderMap) -> Option<axum::response::Response> {
    let version = headers
        .get(HDR_TUS_RESUMABLE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if version == Some(TUS_RESUMABLE) {
        return None;
    }
    let mut response = AppError::precondition_failed("Tus-Resumable: 1.0.0 header is required")
        .with_header("Tus-Resumable")
        .into_response();
    response
        .headers_mut()
        .insert(HDR_TUS_VERSION, HeaderValue::from_static(TUS_RESUMABLE));
    Some(response)
}

pub(crate) fn is_offset_octet_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|ct| ct.trim().eq_ignore_ascii_case(OFFSET_OCTET_STREAM))
        })
}

pub(crate) fn parse_upload_length(headers: &HeaderMap) -> Result<u64, AppError> {
    headers
        .get(HDR_UPLOAD_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .ok_or_else(|| {
            AppError::bad_request("Upload-Length must be a non-negative integer")
                .with_header("Upload-Length")
        })
}

pub(crate) fn parse_upload_offset(headers: &HeaderMap) -> Result<i64, AppError> {
    headers
        .get(HDR_UPLOAD_OFFSET)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&v| v >= 0)
        .ok_or_else(|| {
            AppError::bad_request("Upload-Offset must be a non-negative integer")
                .with_header("Upload-Offset")
        })
}

pub(crate) fn optional_content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

/// Parses TUS `Upload-Metadata: key base64val, key2 base64val2`.
pub(crate) fn parse_upload_metadata(
    headers: &HeaderMap,
) -> Result<HashMap<String, String>, AppError> {
    let mut map = HashMap::new();
    let Some(raw) = headers.get(HDR_UPLOAD_METADATA) else {
        return Ok(map);
    };
    let bad = |msg: &str| AppError::bad_request(msg).with_header("Upload-Metadata");
    let text = raw
        .to_str()
        .map_err(|_| bad("Upload-Metadata must be valid ASCII"))?;
    for pair in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (key, val) = match pair.split_once(' ') {
            Some((k, b64)) => {
                let bytes = STANDARD
                    .decode(b64.trim())
                    .map_err(|_| bad("Upload-Metadata values must be base64"))?;
                let decoded = String::from_utf8(bytes)
                    .map_err(|_| bad("Upload-Metadata values must be UTF-8"))?;
                (k.trim(), decoded)
            }
            None => (pair, String::new()),
        };
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(bad("invalid Upload-Metadata key"));
        }
        map.insert(key.to_owned(), val);
    }
    Ok(map)
}

/// Parses optional TUS `Upload-Checksum: sha256 <base64>`.
pub(crate) fn parse_optional_checksum(
    headers: &HeaderMap,
) -> Result<Option<Sha256Digest>, AppError> {
    let Some(raw) = headers.get(HDR_UPLOAD_CHECKSUM) else {
        return Ok(None);
    };
    let bad = |msg: &str| AppError::bad_request(msg).with_header("Upload-Checksum");
    let text = raw
        .to_str()
        .map_err(|_| bad("Upload-Checksum must be ASCII"))?;
    let (algo, b64) = text
        .trim()
        .split_once(' ')
        .ok_or_else(|| bad("Upload-Checksum must be 'sha256 <base64>'"))?;
    if !algo.eq_ignore_ascii_case("sha256") {
        return Err(bad(
            "unsupported Upload-Checksum algorithm; only sha256 is supported",
        ));
    }
    let bytes = STANDARD
        .decode(b64.trim())
        .map_err(|_| bad("Upload-Checksum digest must be valid base64"))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| bad("Upload-Checksum sha256 digest must decode to 32 bytes"))?;
    Ok(Some(Sha256Digest::from(arr)))
}

pub(super) fn tus_base_headers(
    offset: i64,
    expires_at: i64,
    completed: Option<&CompletedTusFile>,
) -> Result<HeaderMap, AppError> {
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(offset));
    headers.insert(HDR_UPLOAD_EXPIRES, http_date_header(expires_at)?);
    if let Some(done) = completed {
        headers.insert(HDR_FVOCI_FILE_ID, header_value(&done.file_id)?);
        let encoded_name = STANDARD.encode(done.name.as_bytes());
        headers.insert(HDR_FVOCI_FILE_NAME_B64, header_value(&encoded_name)?);
    }
    Ok(headers)
}

pub(crate) fn http_date_header(millis: i64) -> Result<HeaderValue, AppError> {
    let time = u64::try_from(millis.max(0))
        .ok()
        .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    header_value(&httpdate::fmt_http_date(time))
}

pub(crate) fn header_value(text: &str) -> Result<HeaderValue, AppError> {
    HeaderValue::from_str(text)
        .map_err(|e| AppError::internal(format_args!("invalid header value {text:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tus_metadata_and_checksum() {
        let mut headers = HeaderMap::new();
        let meta = format!(
            "filename {}, containerId {}",
            STANDARD.encode("보고서.pdf"),
            STANDARD.encode("cid-123")
        );
        headers.insert(HDR_UPLOAD_METADATA, HeaderValue::from_str(&meta).unwrap());
        let parsed = parse_upload_metadata(&headers).unwrap();
        assert_eq!(
            parsed.get("filename").map(String::as_str),
            Some("보고서.pdf")
        );
        assert_eq!(
            parsed.get("containerId").map(String::as_str),
            Some("cid-123")
        );

        let zeros = STANDARD.encode([0_u8; 32]);
        headers.insert(
            HDR_UPLOAD_CHECKSUM,
            HeaderValue::from_str(&format!("sha256 {zeros}")).unwrap(),
        );
        assert_eq!(
            parse_optional_checksum(&headers).unwrap(),
            Some(Sha256Digest::from([0_u8; 32]))
        );
        headers.insert(HDR_UPLOAD_CHECKSUM, HeaderValue::from_static("md5 AAAA"));
        assert!(parse_optional_checksum(&headers).is_err());
    }
}
