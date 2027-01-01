//! What the WebDAV vault tests (`dav_vault*`) share: requests, `PROPFIND` parsing, request
//! bodies, and the users and roles of their containers.

use std::time::Duration;

use fvoci_model::Container;
use fvoci_store::{Store, StoreError};
use reqwest::StatusCode;
use serde_json::json;
use tokio::task::JoinHandle;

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

/// A container that only its maker sees, made at `{TEST_WS}/{kind}` (`wikis`, `boards`,
/// `trips`, `journals` or `courses`) under `title`.
pub(crate) async fn private(ts: &TestServer, kind: &str, title: &str) -> Container {
    ts.client
        .post(
            &format!("{TEST_WS}/{kind}"),
            &json!({"title": title, "visibility": "private"}),
        )
        .await
        .created_json()
}

/// A vault as one device mounts it: what it asks of the server carries the device's token.
#[derive(Clone, Copy)]
pub(crate) struct Mount<'a> {
    ts: &'a TestServer,
    tok: &'a str,
}

impl<'a> Mount<'a> {
    pub(crate) fn new(ts: &'a TestServer, tok: &'a str) -> Self {
        Self { ts, tok }
    }

    pub(crate) async fn send(self, method: &str, path: &str, body: &[u8]) -> DavResp {
        self.send_hdr(method, path, &[], body).await
    }

    pub(crate) async fn send_hdr(
        self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> DavResp {
        dav_send(
            &self.ts.base_url,
            method,
            path,
            Some(self.tok),
            headers,
            body.to_vec(),
        )
        .await
    }

    pub(crate) async fn propfind(self, path: &str, depth: &str) -> DavResp {
        self.send_hdr("PROPFIND", path, &[("depth", depth)], &[])
            .await
    }

    /// Asks, and holds the answer to the status `want`: see [`Mount::check_hdr`].
    pub(crate) async fn check(self, method: &str, path: &str, body: &[u8], want: StatusCode) {
        self.check_hdr(method, path, &[], body, want).await;
    }

    /// Asks with `headers`, and holds the answer to the status `want`. Another status is
    /// told with the request and with what was answered.
    pub(crate) async fn check_hdr(
        self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        want: StatusCode,
    ) {
        let answer = self.send_hdr(method, path, headers, body).await;
        assert_eq!(answer.status, want, "{method} {path}: {}", answer.text());
    }

    /// Moves `src` to `dst`, and holds the answer to the status `want`. Another status is
    /// told with both names and with what was answered.
    pub(crate) async fn mv(self, src: &str, dst: &str, want: StatusCode) {
        let answer = self
            .send_hdr("MOVE", src, &[("destination", dst)], &[])
            .await;
        assert_eq!(
            answer.status,
            want,
            "MOVE {src} to {dst}: {}",
            answer.text()
        );
    }

    /// Locks `path`, and returns the lock's token as the `Lock-Token` header has it.
    pub(crate) async fn lock(self, path: &str) -> String {
        let locked = self.send("LOCK", path, LOCK_XML).await;
        assert_eq!(
            locked.status,
            StatusCode::OK,
            "LOCK {path}: {}",
            locked.text()
        );
        locked.header("lock-token").expect("lock-token").to_owned()
    }

    /// Gives back the lock of `path` that `token` names.
    pub(crate) async fn unlock(self, path: &str, token: &str) {
        let header = [("lock-token", token)];
        self.check_hdr("UNLOCK", path, &header, &[], StatusCode::NO_CONTENT)
            .await;
    }

    /// The text of what is at `path`, which must be there.
    pub(crate) async fn text_at(self, path: &str) -> String {
        let got = self.send("GET", path, &[]).await;
        assert_eq!(got.status, StatusCode::OK, "GET {path}: {}", got.text());
        got.text()
    }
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

/// Which statements a held table keeps waiting.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Held {
    /// All that touch the table.
    Whole,
    /// Those that write to it: what reads it goes on.
    ForWrites,
}

/// A table that statements do not get to for now: a request is stopped at a known point of
/// its way, and what others do meanwhile is seen, or the statement it stands at fails.
///
/// The hold is a transaction of the server's own role, which a sleep keeps open and a
/// cancel ends; the sleep bounds a gate that is left behind.
pub(crate) struct TableGate {
    store: Store,
    table: &'static str,
    held: Held,
    pid: String,
    holding: JoinHandle<Result<u64, StoreError>>,
}

impl TableGate {
    pub(crate) async fn hold(ts: &TestServer, table: &'static str, held: Held) -> Self {
        let gate = Self::queue(ts.system_store(), table, held).await;
        gate.wait_for(&format!("granted AND pid = {}", gate.pid))
            .await;
        gate
    }

    /// Asks for the table, behind all who already wait for it.
    async fn queue(store: Store, table: &'static str, held: Held) -> Self {
        let mode = match held {
            Held::Whole => "ACCESS EXCLUSIVE",
            Held::ForWrites => "SHARE",
        };
        let marker = format!("table gate {}", fvoci_model::new_id());
        let statement = format!(
            "DO $$ BEGIN /* {marker} */ LOCK TABLE {table} IN {mode} MODE; \
             PERFORM pg_sleep(60); END $$"
        );
        let connection = store.clone();
        let holding = tokio::spawn(async move { connection.execute_unchecked(&statement).await });
        let pid = first_text(
            &store,
            &format!(
                "SELECT pid::text FROM pg_locks JOIN pg_stat_activity USING (pid) \
                 WHERE relation = '{table}'::regclass AND query LIKE '%{marker}%' \
                 AND pid <> pg_backend_pid()"
            ),
        )
        .await;
        Self {
            store,
            table,
            held,
            pid,
            holding,
        }
    }

    /// Waits until a request of the server has come to the table and stands before it.
    pub(crate) async fn reached(&self) {
        self.wait_for("NOT granted").await;
    }

    /// Fails the statement that stands before the table: the database cancels it.
    pub(crate) async fn fail_waiting(&self) {
        let pid = self.wait_for("NOT granted").await;
        cancel(&self.store, &pid).await;
    }

    /// Lets the statement that stands before the table through, and keeps the next one that
    /// comes: the queue of a table's lock is first come, first served.
    pub(crate) async fn let_one_through(self) -> Self {
        let next = Self::queue(self.store.clone(), self.table, self.held).await;
        self.open().await;
        next.wait_for(&format!("granted AND pid = {}", next.pid))
            .await;
        next
    }

    pub(crate) async fn open(self) {
        cancel(&self.store, &self.pid).await;
        let ended = self.holding.await.expect("the hold is not aborted");
        assert!(ended.is_err(), "the table was held until now");
    }

    /// Waits for a lock of the table that `condition` picks, and returns whose it is.
    async fn wait_for(&self, condition: &str) -> String {
        let query = format!(
            "SELECT pid::text FROM pg_locks WHERE relation = '{}'::regclass AND {condition} \
             AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
            self.table
        );
        first_text(&self.store, &query).await
    }
}

/// The first row `query` finds, once it finds one.
async fn first_text(store: &Store, query: &str) -> String {
    let found = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let rows = store.texts_unchecked(query).await;
            if let Some(row) = rows.expect("the locks are read").into_iter().next() {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    found.await.unwrap_or_else(|_| panic!("no row of {query}"))
}

async fn cancel(store: &Store, pid: &str) {
    let cancelled = store
        .texts_unchecked(&format!("SELECT pg_cancel_backend({pid})::text"))
        .await
        .expect("a statement of the server's own role is cancelled");
    assert_eq!(cancelled, ["true"], "backend {pid} was still there");
}
