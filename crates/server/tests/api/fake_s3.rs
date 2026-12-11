//! Minimal in-process path-style S3 HTTP server for deterministic tests of S3 call counts,
//! multipart completion extraction, and `.fvoci-ready` cache invalidation.
//!
//! It answers as Cloudflare R2 was measured to (`tests/r2_conformance.rs`): the `ETag` of
//! an object or a part is the MD5 of its bytes, and of a completed upload the MD5 of its
//! parts' MD5s, `-` and their count; a `PUT` or a completion with `If-None-Match: *` is
//! refused where an object is (412), and such a completion ends the upload; a completion
//! that names another `ETag` than a part's is refused (400) and the upload kept; and an
//! open upload is listed under another identifier than the one it was given, a new one
//! each time, which `AbortMultipartUpload` takes.
#![allow(
    dead_code,
    reason = "the API tests use its controls, the founders' parity case its bucket alone"
)]

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_NONE_MATCH, LAST_MODIFIED, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use fvoci_server::config::S3Config;
use md5::{Digest as _, Md5};
use tokio::net::TcpListener;

const BUCKET: &str = "fvoci-fake-bucket";

/// Minimum non-trailing part size enforced by Cloudflare R2 (5 MiB).
const R2_MIN_PART_BYTES: usize = 5 * 1024 * 1024;

/// Snapshot of HTTP request counters observed by [`FakeS3`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct S3Counts {
    pub(crate) heads: usize,
    pub(crate) gets: usize,
    /// Bytes of objects sent in answer to the counted `GET`s.
    pub(crate) get_bytes: usize,
    pub(crate) puts: usize,
    pub(crate) deletes: usize,
    pub(crate) ready_puts: usize,
    pub(crate) ready_gets: usize,
    pub(crate) ready_deletes: usize,
    pub(crate) multipart_creates: usize,
    pub(crate) multipart_parts: usize,
    pub(crate) multipart_completes: usize,
    pub(crate) multipart_aborts: usize,
    pub(crate) list_multiparts: usize,
}

type PendingUpload = (String, BTreeMap<usize, Vec<u8>>, i64);

#[derive(Default)]
struct Inner {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    /// The `ETag`s of the objects completed from parts, which no MD5 of their bytes is.
    completed_etags: Mutex<HashMap<String, String>>,
    /// How many `PUT`s of an object are still to be taken and answered with a fault.
    put_answers_to_lose: AtomicUsize,
    /// Whether a `PUT` whose answer is lost is followed by refusals of every request.
    refusing_after_a_loss: AtomicBool,
    /// How many listings of open uploads were answered: each names them anew.
    listings: AtomicUsize,
    uploads: Mutex<HashMap<String, PendingUpload>>,
    completed_part_sizes: Mutex<HashMap<String, Vec<usize>>>,
    next_upload: AtomicUsize,
    failing: AtomicBool,
    stalled: AtomicBool,
    holding: AtomicBool,
    heads: AtomicUsize,
    gets: AtomicUsize,
    get_bytes: AtomicUsize,
    puts: AtomicUsize,
    deletes: AtomicUsize,
    ready_puts: AtomicUsize,
    ready_gets: AtomicUsize,
    ready_deletes: AtomicUsize,
    multipart_creates: AtomicUsize,
    multipart_parts: AtomicUsize,
    multipart_completes: AtomicUsize,
    multipart_aborts: AtomicUsize,
    list_multiparts: AtomicUsize,
}

/// How a `PUT` of an object fails ([`FakeS3::fail_a_put`]).
#[derive(Debug, Clone, Copy)]
pub(crate) enum FailedPut {
    /// Refused: no object is there.
    Refused,
    /// Taken, and answered with a fault (502): the object is there, and whoever sends
    /// the `PUT` again is not told so.
    Taken,
}

/// Running in-process path-style S3 server on `127.0.0.1:<ephemeral>`.
pub(crate) struct FakeS3 {
    endpoint: String,
    inner: Arc<Inner>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeS3 {
    pub(crate) async fn start() -> Self {
        let inner = Arc::new(Inner::default());
        let app = Router::new()
            .route("/{bucket}", any(handle_bucket))
            .route("/{bucket}/{*key}", any(handle_object))
            // A part may be as large as the server's `upload_part_bytes`.
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(Arc::clone(&inner));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake S3 listener");
        let addr = listener.local_addr().expect("fake S3 local addr");
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            endpoint: addr.to_string(),
            inner,
            task,
        }
    }

    /// Returns an [`S3Config`] pointing at this fake S3 server.
    pub(crate) fn config(&self) -> S3Config {
        S3Config {
            access_key_id: "test-key".to_owned(),
            secret_access_key: "test-secret".to_owned(),
            bucket: BUCKET.to_owned(),
            region: "us-east-1".to_owned(),
            endpoint: self.endpoint.clone(),
            https: false,
            ..S3Config::default()
        }
    }

    /// Returns a snapshot of every counted S3 request so far.
    pub(crate) fn counts(&self) -> S3Counts {
        S3Counts {
            heads: self.inner.heads.load(Ordering::SeqCst),
            gets: self.inner.gets.load(Ordering::SeqCst),
            get_bytes: self.inner.get_bytes.load(Ordering::SeqCst),
            puts: self.inner.puts.load(Ordering::SeqCst),
            deletes: self.inner.deletes.load(Ordering::SeqCst),
            ready_puts: self.inner.ready_puts.load(Ordering::SeqCst),
            ready_gets: self.inner.ready_gets.load(Ordering::SeqCst),
            ready_deletes: self.inner.ready_deletes.load(Ordering::SeqCst),
            multipart_creates: self.inner.multipart_creates.load(Ordering::SeqCst),
            multipart_parts: self.inner.multipart_parts.load(Ordering::SeqCst),
            multipart_completes: self.inner.multipart_completes.load(Ordering::SeqCst),
            multipart_aborts: self.inner.multipart_aborts.load(Ordering::SeqCst),
            list_multiparts: self.inner.list_multiparts.load(Ordering::SeqCst),
        }
    }

    /// Endpoint (`host:port`) for direct HTTP tests against the fake S3 server.
    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Plants a stale open multipart upload (48 h old) directly in the bucket for orphan-sweep tests.
    pub(crate) fn plant_multipart(&self, key: &str, upload_id: &str) {
        let stale = fvoci_server::auth::now_millis() - 48 * 60 * 60 * 1000;
        self.plant_multipart_at(key, upload_id, stale);
    }

    /// Plants an open multipart upload with a specific `initiated_at` timestamp (ms since epoch).
    pub(crate) fn plant_multipart_at(&self, key: &str, upload_id: &str, initiated_at: i64) {
        self.inner.uploads.lock().expect("uploads lock").insert(
            upload_id.to_owned(),
            (key.to_owned(), BTreeMap::new(), initiated_at),
        );
    }

    /// Makes every open multipart upload `millis` older than it is, as the bucket lists it.
    pub(crate) fn age_multiparts(&self, millis: i64) {
        let mut uploads = self.inner.uploads.lock().expect("uploads lock");
        for (_, _, initiated_at) in uploads.values_mut() {
            *initiated_at -= millis;
        }
    }

    /// Number of currently open (uncompleted, unaborted) multipart uploads.
    pub(crate) fn open_multipart_count(&self) -> usize {
        self.inner.uploads.lock().expect("uploads lock").len()
    }

    /// Exact part byte lengths recorded when multipart upload for `key` completed.
    pub(crate) fn recorded_part_sizes(&self, key: &str) -> Option<Vec<usize>> {
        self.inner
            .completed_part_sizes
            .lock()
            .expect("part sizes lock")
            .get(key)
            .cloned()
    }

    /// Keys of every completed multipart upload recorded by this fake S3 server.
    pub(crate) fn recorded_multipart_keys(&self) -> Vec<String> {
        self.inner
            .completed_part_sizes
            .lock()
            .expect("part sizes lock")
            .keys()
            .cloned()
            .collect()
    }

    /// Forces every S3 request to return `403 AccessDenied` immediately (non-retryable by
    /// `object_store`), simulating an operational credential/bucket failure.
    pub(crate) fn fail_requests(&self) {
        self.inner.failing.store(true, Ordering::SeqCst);
    }

    /// Restores normal S3 request handling after [`Self::fail_requests`],
    /// [`Self::stall_requests`] and [`Self::hold_bodies`]: the requests and the bytes
    /// held are answered.
    pub(crate) fn recover_requests(&self) {
        self.inner.failing.store(false, Ordering::SeqCst);
        self.inner
            .refusing_after_a_loss
            .store(false, Ordering::SeqCst);
        self.inner.stalled.store(false, Ordering::SeqCst);
        self.inner.holding.store(false, Ordering::SeqCst);
    }

    /// Answers every `GET` of a whole object with its head and the first half of its
    /// bytes, and holds the rest until [`Self::recover_requests`], as a bucket whose
    /// metadata answers while the nodes that hold the data do not.
    pub(crate) fn hold_bodies(&self) {
        self.inner.holding.store(true, Ordering::SeqCst);
    }

    /// Holds every S3 request without an answer, as a bucket that stops answering
    /// does, until [`Self::recover_requests`].
    pub(crate) fn stall_requests(&self) {
        self.inner.stalled.store(true, Ordering::SeqCst);
    }

    /// Takes the next `count` `PUT`s of an object and answers each with a fault (502), as
    /// a gateway that lost the store's answer does: the object is there all the same.
    pub(crate) fn lose_put_answers(&self, count: usize) {
        self.inner
            .put_answers_to_lose
            .store(count, Ordering::SeqCst);
    }

    /// Refuses every request from the next `PUT` of an object on, as
    /// [`Self::fail_requests`] does, until [`Self::recover_requests`]; that `PUT` is
    /// refused too, or taken first, as `put` says.
    pub(crate) fn fail_a_put(&self, put: FailedPut) {
        match put {
            FailedPut::Refused => self.fail_requests(),
            FailedPut::Taken => {
                self.inner
                    .refusing_after_a_loss
                    .store(true, Ordering::SeqCst);
                self.lose_put_answers(1);
            }
        }
    }

    /// Whether the bucket holds an object at `key` (after the bucket).
    pub(crate) fn has_object(&self, key: &str) -> bool {
        self.inner
            .objects
            .lock()
            .expect("objects lock")
            .contains_key(key)
    }

    /// Replaces the bytes of the object at `key` (after the bucket), as a write past
    /// the server would.
    pub(crate) fn put_object(&self, key: &str, bytes: Vec<u8>) {
        self.inner
            .objects
            .lock()
            .expect("objects lock")
            .insert(key.to_owned(), bytes);
        self.inner
            .completed_etags
            .lock()
            .expect("etags lock")
            .remove(key);
    }
}

/// The MD5 of `bytes` in hex, as the bucket's `ETag` of them.
fn md5_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(32);
    for byte in Md5::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The quoted `ETag` of the object at `key`, which holds `data`.
fn etag_of(inner: &Inner, key: &str, data: &[u8]) -> HeaderValue {
    let completed = inner.completed_etags.lock().expect("etags lock");
    let etag = completed.get(key).cloned().unwrap_or_else(|| md5_hex(data));
    HeaderValue::from_str(&format!("\"{etag}\"")).expect("an ETag")
}

/// The answer to a write refused for the object at its key (`If-None-Match: *`).
fn precondition_failed() -> Response {
    (
        StatusCode::PRECONDITION_FAILED,
        [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))],
        "<Error><Code>PreconditionFailed</Code><Message>an object is at the key</Message></Error>",
    )
        .into_response()
}

/// Whether the request writes only where no object is.
fn only_if_none(headers: &HeaderMap) -> bool {
    headers
        .get(IF_NONE_MATCH)
        .is_some_and(|value| value.as_bytes() == b"*")
}

/// The identifier an upload was given, of one it is listed or named by.
fn given_id(named: &str) -> &str {
    named
        .strip_prefix("listed-")
        .and_then(|rest| rest.split_once('.'))
        .map_or(named, |(_, given)| given)
}

/// Waits while requests are held ([`FakeS3::stall_requests`]).
async fn wait_while_stalled(inner: &Inner) {
    while inner.stalled.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The bytes of a whole object while the bucket holds bodies ([`FakeS3::hold_bodies`]):
/// the first half at once, the rest once it holds them no more.
fn held_body(inner: &Arc<Inner>, data: &[u8]) -> axum::body::Body {
    let (first, rest) = data.split_at(data.len() / 2);
    let first = Bytes::copy_from_slice(first);
    let rest = Bytes::copy_from_slice(rest);
    let inner = Arc::clone(inner);
    let rest = async move {
        while inner.holding.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, std::io::Error>(rest)
    };
    axum::body::Body::from_stream(futures_util::StreamExt::chain(
        futures_util::stream::iter([Ok(first)]),
        futures_util::stream::once(rest),
    ))
}

impl Drop for FakeS3 {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn access_denied() -> Response {
    (
        StatusCode::FORBIDDEN,
        [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))],
        "<Error><Code>AccessDenied</Code><Message>injected failure</Message></Error>",
    )
        .into_response()
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))],
        "<Error><Code>NoSuchKey</Code><Message>missing</Message></Error>",
    )
        .into_response()
}

/// What a `Range` header asks of an object of `total` bytes.
enum AskedRange {
    /// The bytes from the first to the last, both in.
    Bytes(usize, usize),
    /// A range that begins past the object: S3 answers `416`.
    NotSatisfiable,
    /// No range S3 reads: the whole object is sent.
    Whole,
}

fn parse_range_header(header: &str, total: usize) -> AskedRange {
    let Some((start_s, end_s)) = header
        .strip_prefix("bytes=")
        .and_then(|spec| spec.split_once('-'))
    else {
        return AskedRange::Whole;
    };
    let Ok(start) = start_s.parse::<usize>() else {
        return AskedRange::Whole;
    };
    if start >= total {
        return AskedRange::NotSatisfiable;
    }
    let end = if end_s.is_empty() {
        total - 1
    } else {
        match end_s.parse::<usize>() {
            Ok(end) => end.min(total - 1),
            Err(_) => return AskedRange::Whole,
        }
    };
    if end >= start {
        AskedRange::Bytes(start, end)
    } else {
        AskedRange::Whole
    }
}

fn is_ready_key(key: &str) -> bool {
    key.ends_with(".fvoci-ready")
}

async fn handle_bucket(
    State(inner): State<Arc<Inner>>,
    Path(bucket): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    method: axum::http::Method,
    body: Bytes,
) -> Response {
    if bucket != BUCKET {
        return not_found();
    }
    wait_while_stalled(&inner).await;
    if inner.failing.load(Ordering::SeqCst) {
        return access_denied();
    }
    if method == axum::http::Method::GET && query.contains_key("uploads") {
        inner.list_multiparts.fetch_add(1, Ordering::SeqCst);
        let listing = inner.listings.fetch_add(1, Ordering::SeqCst) + 1;
        let prefix = query.get("prefix").map_or("", String::as_str);
        let uploads = inner.uploads.lock().expect("uploads lock");
        let mut items_xml = String::new();
        for (upload_id, (key, _, initiated_at)) in uploads.iter() {
            if !prefix.is_empty() && !key.starts_with(prefix) {
                continue;
            }
            let ts = jiff::Timestamp::from_millisecond(*initiated_at)
                .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
            let _ = std::fmt::Write::write_fmt(
                &mut items_xml,
                format_args!(
                    "<Upload><Key>{key}</Key><UploadId>listed-{listing}.{upload_id}</UploadId>\
                     <Initiated>{ts}</Initiated></Upload>"
                ),
            );
        }
        let xml = format!(
            "<ListMultipartUploadsResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
             <Bucket>{bucket}</Bucket><Prefix>{prefix}</Prefix><IsTruncated>false</IsTruncated>\
             {items_xml}</ListMultipartUploadsResult>"
        );
        return (
            StatusCode::OK,
            [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))],
            xml,
        )
            .into_response();
    }
    if method == axum::http::Method::POST && query.contains_key("delete") {
        let xml = String::from_utf8_lossy(&body);
        let mut objects = inner.objects.lock().expect("objects lock");
        let mut deleted_xml = String::new();
        let mut rest = xml.as_ref();
        while let Some(start) = rest.find("<Key>") {
            let after_open = &rest[start + 5..];
            let Some(end) = after_open.find("</Key>") else {
                break;
            };
            let key = &after_open[..end];
            if is_ready_key(key) {
                inner.ready_deletes.fetch_add(1, Ordering::SeqCst);
            } else {
                inner.deletes.fetch_add(1, Ordering::SeqCst);
            }
            objects.remove(key);
            deleted_xml.push_str("<Deleted><Key>");
            deleted_xml.push_str(key);
            deleted_xml.push_str("</Key></Deleted>");
            rest = &after_open[end + 6..];
        }
        let response_xml = format!(
            "<DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{deleted_xml}</DeleteResult>"
        );
        return (
            StatusCode::OK,
            [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))],
            response_xml,
        )
            .into_response();
    }
    StatusCode::BAD_REQUEST.into_response()
}

async fn handle_object(
    State(inner): State<Arc<Inner>>,
    Path((bucket, key)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if bucket != BUCKET {
        return not_found();
    }
    if is_ready_key(&key) && method == axum::http::Method::PUT {
        // Counted when asked, also when held or refused.
        inner.ready_puts.fetch_add(1, Ordering::SeqCst);
    }
    wait_while_stalled(&inner).await;
    if inner.failing.load(Ordering::SeqCst) {
        return access_denied();
    }
    match method {
        axum::http::Method::POST => handle_post(&inner, &bucket, &key, &query, &headers, &body),
        axum::http::Method::PUT => handle_put(&inner, &key, &query, &headers, &body),
        axum::http::Method::HEAD => handle_head(&inner, &key),
        axum::http::Method::GET => handle_get(&inner, &key, &headers),
        axum::http::Method::DELETE => handle_delete(&inner, &key, &query),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn handle_post(
    inner: &Inner,
    bucket: &str,
    key: &str,
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    if query.contains_key("uploads") {
        inner.multipart_creates.fetch_add(1, Ordering::SeqCst);
        let id = format!(
            "up-{}",
            inner.next_upload.fetch_add(1, Ordering::SeqCst) + 1
        );
        inner.uploads.lock().expect("uploads lock").insert(
            id.clone(),
            (
                key.to_owned(),
                BTreeMap::new(),
                fvoci_server::auth::now_millis(),
            ),
        );
        let xml = format!(
            "<InitiateMultipartUploadResult><Bucket>{bucket}</Bucket><Key>{key}</Key><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"
        );
        return in_xml(StatusCode::OK, xml);
    }
    if let Some(upload_id) = query.get("uploadId") {
        let mut uploads = inner.uploads.lock().expect("uploads lock");
        let Some((stored_key, parts, _)) = uploads.get(upload_id) else {
            return not_found();
        };
        if only_if_none(headers)
            && inner
                .objects
                .lock()
                .expect("objects lock")
                .contains_key(stored_key)
        {
            uploads.remove(upload_id);
            return precondition_failed();
        }
        let part_etags: Vec<String> = parts.values().map(|part| md5_hex(part)).collect();
        let named = String::from_utf8_lossy(body);
        if part_etags.iter().any(|etag| !named.contains(etag.as_str())) {
            let named = "<Error><Code>InvalidPart</Code><Message>a part is not the one named</Message></Error>";
            return in_xml(StatusCode::BAD_REQUEST, named.to_owned());
        }
        let sizes: Vec<usize> = parts.values().map(Vec::len).collect();
        if sizes.len() >= 2 {
            let expected = sizes[0];
            if expected < R2_MIN_PART_BYTES
                || sizes[..sizes.len() - 1].iter().any(|&len| len != expected)
            {
                let xml = format!(
                    "<Error><Code>InvalidPart</Code><Message>Cloudflare R2 requires equal \
                     non-trailing part lengths >= 5 MiB; got {sizes:?}</Message></Error>"
                );
                return in_xml(StatusCode::BAD_REQUEST, xml);
            }
        }
        let stored_key = stored_key.clone();
        let (_, parts, _) = uploads.remove(upload_id).expect("checked above");
        drop(uploads);
        inner.multipart_completes.fetch_add(1, Ordering::SeqCst);
        inner
            .completed_part_sizes
            .lock()
            .expect("part sizes lock")
            .insert(stored_key.clone(), sizes);
        let mut joined = Vec::new();
        let mut digests = Vec::new();
        for chunk in parts.into_values() {
            digests.extend_from_slice(&Md5::digest(&chunk));
            joined.extend_from_slice(&chunk);
        }
        let etag = format!("{}-{}", md5_hex(&digests), part_etags.len());
        inner
            .objects
            .lock()
            .expect("objects lock")
            .insert(stored_key.clone(), joined);
        inner
            .completed_etags
            .lock()
            .expect("etags lock")
            .insert(stored_key.clone(), etag.clone());
        let xml = format!(
            "<CompleteMultipartUploadResult><Location>/{bucket}/{stored_key}</Location><Bucket>{bucket}</Bucket><Key>{stored_key}</Key><ETag>\"{etag}\"</ETag></CompleteMultipartUploadResult>"
        );
        return in_xml(StatusCode::OK, xml);
    }
    StatusCode::BAD_REQUEST.into_response()
}

/// An answer whose body is XML.
fn in_xml(status: StatusCode, body: String) -> Response {
    let xml = [(CONTENT_TYPE, HeaderValue::from_static("application/xml"))];
    (status, xml, body).into_response()
}

fn handle_put(
    inner: &Inner,
    key: &str,
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    if let (Some(upload_id), Some(part_str)) = (query.get("uploadId"), query.get("partNumber")) {
        inner.multipart_parts.fetch_add(1, Ordering::SeqCst);
        let part_num: usize = part_str.parse().unwrap_or(0);
        let mut uploads = inner.uploads.lock().expect("uploads lock");
        let Some((_, parts, _)) = uploads.get_mut(upload_id) else {
            return not_found();
        };
        parts.insert(part_num, body.to_vec());
        let etag = format!("\"{}\"", md5_hex(body));
        return (
            StatusCode::OK,
            [(ETAG, HeaderValue::from_str(&etag).expect("etag"))],
        )
            .into_response();
    }
    if !is_ready_key(key) {
        inner.puts.fetch_add(1, Ordering::SeqCst);
    }
    {
        let mut objects = inner.objects.lock().expect("objects lock");
        if only_if_none(headers) && objects.contains_key(key) {
            return precondition_failed();
        }
        objects.insert(key.to_owned(), body.to_vec());
    }
    inner
        .completed_etags
        .lock()
        .expect("etags lock")
        .remove(key);
    if !is_ready_key(key)
        && inner
            .put_answers_to_lose
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
    {
        let refusing = inner.refusing_after_a_loss.load(Ordering::SeqCst);
        inner.failing.fetch_or(refusing, Ordering::SeqCst);
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let etag = HeaderValue::from_str(&format!("\"{}\"", md5_hex(body))).expect("an ETag");
    (StatusCode::OK, [(ETAG, etag)]).into_response()
}

fn handle_head(inner: &Inner, key: &str) -> Response {
    inner.heads.fetch_add(1, Ordering::SeqCst);
    let objects = inner.objects.lock().expect("objects lock");
    let Some(data) = objects.get(key) else {
        return not_found();
    };
    (
        StatusCode::OK,
        [
            (
                CONTENT_LENGTH,
                HeaderValue::from_str(&data.len().to_string()).expect("len"),
            ),
            (ETAG, etag_of(inner, key, data)),
            (
                LAST_MODIFIED,
                HeaderValue::from_static("Wed, 01 Jan 2025 00:00:00 GMT"),
            ),
        ],
    )
        .into_response()
}

fn handle_get(inner: &Arc<Inner>, key: &str, headers: &HeaderMap) -> Response {
    if is_ready_key(key) {
        inner.ready_gets.fetch_add(1, Ordering::SeqCst);
    } else {
        inner.gets.fetch_add(1, Ordering::SeqCst);
    }
    let objects = inner.objects.lock().expect("objects lock");
    let Some(data) = objects.get(key) else {
        return not_found();
    };
    let asked = headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .map_or(AskedRange::Whole, |range| {
            parse_range_header(range, data.len())
        });
    if let AskedRange::NotSatisfiable = asked {
        return (
            StatusCode::RANGE_NOT_SATISFIABLE,
            [
                (CONTENT_TYPE, HeaderValue::from_static("application/xml")),
                (
                    CONTENT_RANGE,
                    HeaderValue::from_str(&format!("bytes */{}", data.len())).expect("range"),
                ),
            ],
            "<Error><Code>InvalidRange</Code><Message>The requested range is not satisfiable</Message></Error>",
        )
            .into_response();
    }
    let counted = !is_ready_key(key);
    if let AskedRange::Bytes(start, end) = asked {
        let slice = data[start..=end].to_vec();
        if counted {
            inner.get_bytes.fetch_add(slice.len(), Ordering::SeqCst);
        }
        let content_range = format!("bytes {start}-{end}/{}", data.len());
        return (
            StatusCode::PARTIAL_CONTENT,
            [
                (
                    CONTENT_LENGTH,
                    HeaderValue::from_str(&slice.len().to_string()).expect("len"),
                ),
                (
                    CONTENT_RANGE,
                    HeaderValue::from_str(&content_range).expect("range"),
                ),
                (ETAG, etag_of(inner, key, data)),
                (
                    LAST_MODIFIED,
                    HeaderValue::from_static("Wed, 01 Jan 2025 00:00:00 GMT"),
                ),
            ],
            slice,
        )
            .into_response();
    }
    if counted {
        inner.get_bytes.fetch_add(data.len(), Ordering::SeqCst);
    }
    let body = if inner.holding.load(Ordering::SeqCst) {
        held_body(inner, data)
    } else {
        axum::body::Body::from(data.clone())
    };
    (
        StatusCode::OK,
        [
            (
                CONTENT_LENGTH,
                HeaderValue::from_str(&data.len().to_string()).expect("len"),
            ),
            (ETAG, etag_of(inner, key, data)),
            (
                LAST_MODIFIED,
                HeaderValue::from_static("Wed, 01 Jan 2025 00:00:00 GMT"),
            ),
        ],
        body,
    )
        .into_response()
}

fn handle_delete(inner: &Inner, key: &str, query: &HashMap<String, String>) -> Response {
    if let Some(upload_id) = query.get("uploadId") {
        inner.multipart_aborts.fetch_add(1, Ordering::SeqCst);
        inner
            .uploads
            .lock()
            .expect("uploads lock")
            .remove(given_id(upload_id));
        return StatusCode::NO_CONTENT.into_response();
    }
    if is_ready_key(key) {
        inner.ready_deletes.fetch_add(1, Ordering::SeqCst);
    } else {
        inner.deletes.fetch_add(1, Ordering::SeqCst);
    }
    inner.objects.lock().expect("objects lock").remove(key);
    inner
        .completed_etags
        .lock()
        .expect("etags lock")
        .remove(key);
    StatusCode::NO_CONTENT.into_response()
}

/// Sends `body` to the bucket on the `PUT` the server signed, as a browser would.
pub(crate) async fn send(opened: &serde_json::Value, body: &'static [u8]) -> StatusCode {
    put_signed(&opened["put"], body.to_vec()).await.0
}

/// Sends `body` on `signed`, a request the server signed (its URL and headers), and
/// returns the bucket's status and the `ETag` it answered.
pub(crate) async fn put_signed(signed: &serde_json::Value, body: Vec<u8>) -> (StatusCode, String) {
    let mut request = reqwest::Client::new()
        .put(signed["url"].as_str().expect("a URL"))
        .body(body);
    for (name, value) in signed["headers"].as_object().expect("headers") {
        request = request.header(name, value.as_str().expect("a value"));
    }
    // An error of the request's says its URL, which is a secret while it lasts.
    let answer = request.send().await.map_err(reqwest::Error::without_url);
    let answer = answer.expect("the bucket answers");
    let etag = answer
        .headers()
        .get("etag")
        .and_then(|etag| etag.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (answer.status(), etag)
}

/// The bucket's key of the object an opened upload's `PUT` sends.
pub(crate) fn key_of(opened: &serde_json::Value) -> String {
    key_of_url(opened["put"]["url"].as_str().expect("a URL"))
}

/// The bucket's key of the object a signed `url` writes.
pub(crate) fn key_of_url(url: &str) -> String {
    let path = url.split('?').next().expect("a path");
    let after_bucket = path.splitn(5, '/').nth(4).expect("a key after the bucket");
    after_bucket.to_owned()
}
