//! Shared WebDAV vault test helpers for `dav_vault` and `dav_vault_clients`.

use reqwest::StatusCode;

use crate::common::{TEST_WS, TestServer};
use crate::dav_client::{DavResp, dav_send};

/// Minimal `<D:response>` metadata extracted from a WebDAV `PROPFIND` XML payload.
#[derive(Debug, Clone)]
pub(crate) struct PropEntry {
    pub(crate) href: String,
    pub(crate) content_length: Option<u64>,
    pub(crate) etag: Option<String>,
}

/// Parses `<D:response>` blocks from a `PROPFIND` response body.
pub(crate) fn parse_propfind_entries(xml: &str) -> Vec<PropEntry> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<D:response>") {
        let after = &rest[start + "<D:response>".len()..];
        let Some(end) = after.find("</D:response>") else {
            break;
        };
        let block = &after[..end];
        out.push(PropEntry {
            href: xml_tag_text(block, "D:href").unwrap_or_default(),
            content_length: xml_tag_text(block, "D:getcontentlength").and_then(|s| s.parse().ok()),
            etag: xml_tag_text(block, "D:getetag").map(|s| s.replace("&quot;", "\"")),
        });
        rest = &after[end + "</D:response>".len()..];
    }
    out
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].to_owned())
}

/// Percent-encodes a single URI path segment (UTF-8 safe for Korean, spaces, parens).
pub(crate) fn enc(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for byte in seg.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(crate) async fn send(
    ts: &TestServer,
    method: &str,
    path: &str,
    tok: &str,
    body: &[u8],
) -> DavResp {
    dav_send(&ts.base_url, method, path, Some(tok), &[], body.to_vec()).await
}

pub(crate) async fn send_hdr(
    ts: &TestServer,
    method: &str,
    path: &str,
    tok: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> DavResp {
    dav_send(
        &ts.base_url,
        method,
        path,
        Some(tok),
        headers,
        body.to_vec(),
    )
    .await
}

pub(crate) async fn propfind(ts: &TestServer, path: &str, tok: &str, depth: &str) -> DavResp {
    send_hdr(ts, "PROPFIND", path, tok, &[("depth", depth)], &[]).await
}

pub(crate) async fn check(
    ts: &TestServer,
    method: &str,
    path: &str,
    tok: &str,
    body: &[u8],
    want: StatusCode,
) {
    assert_eq!(
        send(ts, method, path, tok, body).await.status,
        want,
        "{method} {path}"
    );
}

pub(crate) async fn check_hdr(
    ts: &TestServer,
    method: &str,
    path: &str,
    tok: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    want: StatusCode,
) {
    assert_eq!(
        send_hdr(ts, method, path, tok, headers, body).await.status,
        want,
        "{method} {path}"
    );
}

pub(crate) async fn upload_via_rest_multipart(
    ts: &TestServer,
    container_id: &str,
    name: &str,
    bytes: &[u8],
) {
    let url = format!(
        "{}/api/v1{TEST_WS}/containers/{container_id}/files",
        ts.base_url
    );
    let part = reqwest::multipart::Part::bytes(bytes.to_vec())
        .file_name(name.to_owned())
        .mime_str("image/png")
        .expect("mime");
    let form = reqwest::multipart::Form::new().part("file", part);
    let resp = reqwest::Client::new()
        .post(&url)
        .header("cookie", format!("fvoci_session={}", ts.client.token))
        .header("x-requested-with", "XMLHttpRequest")
        .multipart(form)
        .send()
        .await
        .expect("multipart upload");
    assert_eq!(resp.status(), StatusCode::CREATED, "REST upload {name}");
}
