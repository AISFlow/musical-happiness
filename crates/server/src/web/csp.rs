//! The `Content-Security-Policy` of `index.html`: the strict policy, with the hashes of
//! the inline scripts the build lists in `csp.json`, plus any validated upload bucket or
//! direct basemap origin the operator configured.

use axum::http::HeaderValue;
use serde::Deserialize;

use crate::config::is_policy_origin;

/// The policy of `index.html` if even the strict policy without hashes could not be made
/// a header (it always can): nothing loads, so the page fails where it is seen.
const INDEX_DOCUMENT_POLICY: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'";

/// Build-generated inline script hash manifest (`dist/csp.json`).
#[derive(Deserialize)]
pub(super) struct CspManifest {
    #[serde(rename = "script-src")]
    pub(super) script_src: Vec<String>,
}

/// Validates a `'sha256-...'` source expression from `csp.json` (exact 32-byte digest).
fn is_valid_csp_hash_source(token: &str) -> bool {
    use base64::Engine as _;
    token
        .strip_prefix("'sha256-")
        .and_then(|rest| rest.strip_suffix('\''))
        .and_then(|digest| {
            base64::engine::general_purpose::STANDARD
                .decode(digest)
                .ok()
        })
        .is_some_and(|bytes| bytes.len() == 32)
}

/// Whether every configured external connect origin is valid for `Content-Security-Policy`.
pub(super) fn has_valid_policy_origins(
    upload_origin: Option<&str>,
    map_origin: Option<&str>,
) -> bool {
    [upload_origin, map_origin]
        .into_iter()
        .flatten()
        .all(is_policy_origin)
}

/// The policy of `index.html` when `csp.json` is not there or not as the build writes
/// it: the strict policy with no hash, closed rather than open. The inline start script
/// is refused and the app does not start, which is seen at once, where a policy without
/// `script-src` would let any injected script run unnoticed.
pub(super) fn index_csp_without_hashes(
    upload_origin: Option<&str>,
    map_origin: Option<&str>,
) -> HeaderValue {
    strict_index_csp(&[], upload_origin, map_origin)
        .unwrap_or_else(|| HeaderValue::from_static(INDEX_DOCUMENT_POLICY))
}

/// Builds the strict production Content-Security-Policy matching the E2E/preview server.
/// `connect-src` names the page's own origin plus any validated `upload_origin` and
/// `map_origin` (deduplicated in stable order), and nothing wider.
pub(super) fn strict_index_csp(
    script_hashes: &[String],
    upload_origin: Option<&str>,
    map_origin: Option<&str>,
) -> Option<HeaderValue> {
    let mut script_src = String::from("script-src 'self'");
    for hash in script_hashes {
        if !is_valid_csp_hash_source(hash) {
            return None;
        }
        script_src.push(' ');
        script_src.push_str(hash);
    }
    let mut origins: Vec<&str> = Vec::with_capacity(2);
    for origin in [upload_origin, map_origin].into_iter().flatten() {
        if !is_policy_origin(origin) {
            return None;
        }
        if !origins.iter().any(|seen| seen.eq_ignore_ascii_case(origin)) {
            origins.push(origin);
        }
    }
    let connect_src = if origins.is_empty() {
        "connect-src 'self'".to_owned()
    } else {
        let joined = origins.join(" ");
        format!("connect-src 'self' {joined}")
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
            assert!(!is_policy_origin(bad), "{bad}");
            assert!(strict_index_csp(&[], Some(bad), None).is_none(), "{bad}");
            assert!(strict_index_csp(&[], None, Some(bad)).is_none(), "{bad}");
            assert!(
                strict_index_csp(&[], Some("https://maps.fvoci.com"), Some(bad)).is_none(),
                "{bad}"
            );
        }
        assert!(is_policy_origin(
            "https://bucket.abc.r2.cloudflarestorage.com"
        ));
        assert!(is_policy_origin("https://maps.fvoci.com"));
        assert!(is_policy_origin("http://127.0.0.1:26952"));
    }

    #[test]
    fn connect_src_combines_and_deduplicates_upload_and_map_origins() {
        let bucket = "https://fvoci.abc.r2.cloudflarestorage.com";
        let maps = "https://maps.fvoci.com";

        let maps_only = strict_index_csp(&[], None, Some(maps)).expect("maps only");
        assert!(
            maps_only
                .to_str()
                .expect("ascii")
                .contains("; connect-src 'self' https://maps.fvoci.com; ")
        );

        let both = strict_index_csp(&[], Some(bucket), Some(maps)).expect("both origins");
        assert!(
            both.to_str()
                .expect("ascii")
                .contains(&format!("; connect-src 'self' {bucket} {maps}; "))
        );

        let dedup = strict_index_csp(&[], Some(maps), Some(maps)).expect("dedup");
        assert!(
            dedup
                .to_str()
                .expect("ascii")
                .contains("; connect-src 'self' https://maps.fvoci.com; ")
        );
    }
}
