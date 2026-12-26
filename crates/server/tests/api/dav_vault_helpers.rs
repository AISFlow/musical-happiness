//! What the WebDAV vault tests (`dav_vault*`) share: requests, `PROPFIND` parsing, request
//! bodies, and the users and roles of their containers.

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Client, TEST_WS, TestServer};
use crate::dav_client::{DavResp, dav_send};

/// The body of a `LOCK` that asks for an exclusive write lock.
pub(crate) const LOCK_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:exclusive/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner><D:href>mailto:owner@fvoci.test</D:href></D:owner>
</D:lockinfo>"#;

/// The body of a `PROPPATCH` that sets one dead property.
pub(crate) const PROPPATCH_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:propertyupdate xmlns:D="DAV:">
  <D:set><D:prop><Z:custom xmlns:Z="http://example.test/ns">ok</Z:custom></D:prop></D:set>
</D:propertyupdate>"#;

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

/// The identifier of the account `client` is signed in to.
pub(crate) async fn user_id_of(client: &Client) -> String {
    client.me().await.id
}

/// Gives `user_id` the role `role` on a container of the test workspace, as the first user.
pub(crate) async fn set_member_role(
    ts: &TestServer,
    container_id: &str,
    user_id: &str,
    role: &str,
) {
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{container_id}/members"),
            &json!({"userId": user_id, "role": role}),
        )
        .await
        .check_ok();
}

/// Runs `during` while every statement that touches `table` waits: a request is stopped at
/// a known point of its way, and what others do meanwhile is seen. `during` is given a
/// [`TableGate`] to wait on; the table is free again once it is done.
pub(crate) async fn while_table_is_held<T>(
    ts: &TestServer,
    table: &str,
    during: impl AsyncFnOnce(&TableGate<'_>) -> T,
) -> T {
    ts.execute_as_administrator("CREATE TABLE gate_opened (at timestamptz)")
        .await;
    let hold = format!(
        "DO $$ BEGIN LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE; \
         WHILE NOT EXISTS (SELECT 1 FROM gate_opened) LOOP PERFORM pg_sleep(0.02); END LOOP; \
         END $$"
    );
    let gate = TableGate { ts, table };
    let ((), done) = tokio::join!(ts.execute_as_administrator(&hold), async {
        gate.wait_for("mode = 'AccessExclusiveLock' AND granted")
            .await;
        let done = during(&gate).await;
        ts.execute_as_administrator("INSERT INTO gate_opened VALUES (now())")
            .await;
        done
    });
    ts.execute_as_administrator("DROP TABLE gate_opened").await;
    done
}

/// A table no statement gets to, for now.
pub(crate) struct TableGate<'a> {
    ts: &'a TestServer,
    table: &'a str,
}

impl TableGate<'_> {
    /// Waits until a request of the server has come to the table and stands before it.
    pub(crate) async fn reached(&self) {
        self.wait_for("NOT granted").await;
    }

    async fn wait_for(&self, condition: &str) {
        let query = format!(
            "SELECT 1::text FROM pg_locks WHERE relation = '{}'::regclass AND {condition} \
             AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
            self.table
        );
        let store = self.ts.system_store();
        tokio::time::timeout(Duration::from_secs(20), async {
            while store
                .texts_unchecked(&query)
                .await
                .expect("the locks are read")
                .is_empty()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no lock of {} with {condition}", self.table));
    }
}
