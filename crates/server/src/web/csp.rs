//! The `Content-Security-Policy` of `index.html`: the strict policy, with the hashes of
//! the inline scripts the build lists in `csp.json`, and the bucket's origin when the
//! app sends files to it itself.

use axum::http::HeaderValue;
use serde::Deserialize;

/// The policy of `index.html` if even the strict policy without hashes could not be made
/// a header (it always can): nothing loads, so the page fails where it is seen.
const INDEX_DOCUMENT_POLICY: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'";

/// Build-generated inline script hash manifest (`dist/csp.json`).
#[derive(Deserialize)]
pub(super) struct CspManifest {
    #[serde(rename = "script-src")]
    pub(super) script_src: Vec<String>,
}

/// Validates a `'sha256-...'` source expression from `csp.json`.
fn is_valid_csp_hash_source(token: &str) -> bool {
    let Some(digest) = token
        .strip_prefix("'sha256-")
        .and_then(|rest| rest.strip_suffix('\''))
    else {
        return false;
    };
    !digest.is_empty()
        && digest.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
        })
}

/// Whether `origin` is one origin a policy may name: `http(s)://` and a host, with a port
/// or not, and nothing a policy reads as a separator or a wildcard.
fn is_one_origin(origin: &str) -> bool {
    let Some(host) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    !host.is_empty()
        && host.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':' | b'[' | b']')
        })
}

/// The policy of `index.html` when `csp.json` is not there or not as the build writes
/// it: the strict policy with no hash, closed rather than open. The inline start script
/// is refused and the app does not start, which is seen at once, where a policy without
/// `script-src` would let any injected script run unnoticed.
pub(super) fn index_csp_without_hashes(upload_origin: Option<&str>) -> HeaderValue {
    strict_index_csp(&[], upload_origin)
        .unwrap_or_else(|| HeaderValue::from_static(INDEX_DOCUMENT_POLICY))
}

/// Builds the strict production Content-Security-Policy matching the E2E/preview server.
/// `connect-src` names the page's own origin and `upload_origin`, the bucket the app sends
/// files to when the server signs uploads, and nothing wider.
pub(super) fn strict_index_csp(
    script_hashes: &[String],
    upload_origin: Option<&str>,
) -> Option<HeaderValue> {
    let mut script_src = String::from("script-src 'self'");
    for hash in script_hashes {
        if !is_valid_csp_hash_source(hash) {
            return None;
        }
        script_src.push(' ');
        script_src.push_str(hash);
    }
    let connect_src = match upload_origin {
        None => "connect-src 'self'".to_owned(),
        Some(origin) if is_one_origin(origin) => format!("connect-src 'self' {origin}"),
        Some(_) => return None,
    };
    let policy = [
        "default-src 'self'",
        script_src.as_str(),
        "style-src 'self' 'unsafe-inline'",
        "img-src 'self' blob:",
        "font-src 'self'",
        connect_src.as_str(),
        "worker-src 'self' blob:",
        "object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
    ]
    .join("; ");
    HeaderValue::from_str(&policy).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_that_could_widen_the_policy_is_refused() {
        for bad in [
            "https://*.r2.cloudflarestorage.com",
            "https://a.example https://b.example",
            "https://a.example; script-src *",
            "https://a.example/path",
            "a.example",
            "https://",
        ] {
            assert!(!is_one_origin(bad), "{bad}");
            assert!(strict_index_csp(&[], Some(bad)).is_none(), "{bad}");
        }
        assert!(is_one_origin("https://bucket.abc.r2.cloudflarestorage.com"));
        assert!(is_one_origin("http://127.0.0.1:26952"));
    }
}
