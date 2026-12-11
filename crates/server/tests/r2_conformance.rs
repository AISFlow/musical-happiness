//! What fvoci asks of the bucket, asked of a real bucket: every object-store operation the
//! server relies on, and each rule the signed uploads hold by the store alone.
//!
//! Every test is ignored unless asked for, and then needs these, or it fails:
//!
//! * `FVOCI_R2_CONFORMANCE_ENDPOINT`: the S3 API's URL, without the bucket:
//!   `https://<account>.r2.cloudflarestorage.com` for R2;
//! * `FVOCI_R2_CONFORMANCE_BUCKET`;
//! * `FVOCI_R2_CONFORMANCE_ACCESS_KEY_ID` and `FVOCI_R2_CONFORMANCE_SECRET_ACCESS_KEY`.
//!
//! ```text
//! cargo test --locked --workspace --test r2_conformance -- --ignored --test-threads=4
//! ```
//!
//! Each test writes under a prefix of its own, `conformance-<id>/`, and removes what it
//! wrote, a test that fails too. The server on the bucket (a commit of one upload sent
//! many times at once, the sweep from end to end) is asked in the `api` tests whose
//! names begin `on_the_real_bucket`, which need the same variables and PostgreSQL. `cargo xtask r2-simulator` runs them on Cloudflare's local
//! R2 (Wrangler's `experimental_s3_credentials`, which may change), except those that name
//! what the simulator does not do (`UNSIMULATED` there). A simulator passing is not R2
//! passing: only a run on the real bucket says that R2 holds these.
//!
//! The bucket's rule for uploads in parts left open (its lifecycle) is not read here: a
//! key that reads and writes objects is refused it (403), so the operator's steps name
//! the rule and the sweep does not count on it.
//!
//! Nothing here prints a signed URL, or a key: a failure says what was answered.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::ops::Range;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures_util::future::{BoxFuture, join_all};
use futures_util::{FutureExt as _, TryStreamExt as _};
use fvoci_model::new_id;
use fvoci_server::config::S3Config;
use fvoci_server::storage::{FileBackend, S3Files, SignedRequest, StorageError};
use md5::{Digest as _, Md5};
use object_store::aws::AmazonS3Builder;
use object_store::client::{
    ClientOptions, HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse,
    HttpService, ReqwestConnector,
};
use object_store::path::Path;
use object_store::{
    ObjectStore as _, ObjectStoreExt as _, PutMode, PutOptions, PutPayload, UpdateVersion,
};

/// Ten MiB: the length of every part but the last, as the server cuts files.
const PART: usize = fvoci_model::BLOB_PART_BYTES;

/// The bucket of the run, under a prefix of the test's own.
struct Bucket {
    files: FileBackend,
    config: S3Config,
    /// The uploads in parts opened, aborted at the end.
    opened: Mutex<Vec<(String, String)>>,
}

impl Bucket {
    fn s3(&self) -> &S3Files {
        self.files.multipart().expect("an S3 backend")
    }

    async fn open_parts(&self, path: &str) -> String {
        let id = self
            .s3()
            .create_multipart(path)
            .await
            .expect("an upload in parts");
        self.opened
            .lock()
            .expect("opened")
            .push((path.to_owned(), id.clone()));
        id
    }
}

/// The variable `name`, which a run asks for.
fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!(
            "set FVOCI_R2_CONFORMANCE_ENDPOINT, _BUCKET, _ACCESS_KEY_ID and \
             _SECRET_ACCESS_KEY to run the R2 conformance tests ({name} is not set)"
        )
    })
}

/// The bucket the variables name, under the prefix `conformance-<id>`.
fn bucket() -> Bucket {
    let endpoint = var("FVOCI_R2_CONFORMANCE_ENDPOINT");
    let endpoint = endpoint.trim_end_matches('/');
    let (https, host) = if let Some(host) = endpoint.strip_prefix("https://") {
        (true, host)
    } else if let Some(host) = endpoint.strip_prefix("http://") {
        (false, host)
    } else {
        panic!("FVOCI_R2_CONFORMANCE_ENDPOINT is an http or https URL");
    };
    let bucket = var("FVOCI_R2_CONFORMANCE_BUCKET");
    let config = S3Config {
        access_key_id: var("FVOCI_R2_CONFORMANCE_ACCESS_KEY_ID"),
        secret_access_key: var("FVOCI_R2_CONFORMANCE_SECRET_ACCESS_KEY"),
        public_url: format!("{endpoint}/{bucket}"),
        bucket,
        key_prefix: format!("conformance-{}", new_id()),
        region: "auto".to_owned(),
        endpoint: host.to_owned(),
        https,
        ..S3Config::default()
    };
    let files = S3Files::new(&config).unwrap_or_else(|error| panic!("the bucket: {error}"));
    Bucket {
        files: FileBackend::S3(files),
        config,
        opened: Mutex::new(Vec::new()),
    }
}

/// Runs `test` on the bucket, then removes what it wrote, whether it passed or not.
async fn with_bucket<F, Fut>(test: F)
where
    F: FnOnce(Arc<Bucket>) -> Fut,
    Fut: Future<Output = ()>,
{
    let bucket = Arc::new(bucket());
    let outcome = AssertUnwindSafe(test(Arc::clone(&bucket)))
        .catch_unwind()
        .await;
    let opened = std::mem::take(&mut *bucket.opened.lock().expect("opened"));
    for (path, id) in opened {
        let _ = bucket.s3().abort_multipart(&path, &id).await;
    }
    let left: Vec<String> = bucket
        .files
        .list()
        .map_ok(|object| object.path)
        .try_collect()
        .await
        .unwrap_or_default();
    for path in left {
        let _ = bucket.files.delete(&path).await;
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// Sends `request` with `body`, its headers but those `changed` sets (`None` leaves one
/// out), and returns the status and the `ETag` of the answer. The URL is not printed.
async fn put(
    request: &SignedRequest,
    body: Vec<u8>,
    changed: &[(&str, Option<&str>)],
) -> (u16, Option<String>) {
    let client = reqwest::Client::new();
    let mut builder = client.put(&request.url).body(body);
    for (name, value) in &request.headers {
        match changed
            .iter()
            .find(|(changed, _)| changed.eq_ignore_ascii_case(name))
        {
            Some((_, Some(value))) => builder = builder.header(name, *value),
            Some((_, None)) => {}
            None => builder = builder.header(name, value),
        }
    }
    let answer = builder
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .expect("the bucket answers");
    let etag = answer
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (answer.status().as_u16(), etag)
}

/// The bytes of `path` in `range`, or all of them.
async fn read(bucket: &Bucket, path: &str, range: Option<Range<u64>>) -> Vec<u8> {
    let opened = bucket.files.open(path, range).await.expect("the object");
    let chunks: Vec<Bytes> = opened.stream.try_collect().await.expect("its bytes");
    chunks.concat()
}

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The `ETag` of the object at `path`, without its quotes.
async fn etag_of(bucket: &Bucket, path: &str) -> String {
    let opened = bucket.files.open(path, None).await.expect("the object");
    opened.etag.expect("an ETag").trim_matches('"').to_owned()
}

/// The MD5 of `bytes`, as an `ETag` writes it.
fn md5_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(32);
    for byte in Md5::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// What becomes of the answer to a `PUT` of an object on its way back from the bucket.
#[derive(Debug, Clone, Copy)]
enum Lost {
    /// A gateway answers 502 in its place: the store's client sends the request again.
    ToAGateway,
    /// Nothing arrives in time: the client does not send a create again.
    InTime,
}

/// The store's own HTTP client, which sends every request to the bucket and then loses
/// the answers to the next `PUT`s of an object, as `lose` says. `answered` is what the
/// bucket itself answered each such `PUT`.
#[derive(Debug, Clone, Default)]
struct LosingAnswers {
    lose: Arc<Mutex<VecDeque<Lost>>>,
    answered: Arc<Mutex<Vec<u16>>>,
}

impl LosingAnswers {
    fn lose_next(&self, lost: Lost) {
        self.lose.lock().expect("lose").push_back(lost);
    }

    fn take_answered(&self) -> Vec<u16> {
        std::mem::take(&mut *self.answered.lock().expect("answered"))
    }
}

impl HttpConnector for LosingAnswers {
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        let bucket = ReqwestConnector::default().connect(options)?;
        Ok(HttpClient::new(Losing(bucket, self.clone())))
    }
}

#[derive(Debug)]
struct Losing(HttpClient, LosingAnswers);

impl HttpService for Losing {
    fn call<'a, 'b>(
        &'a self,
        request: HttpRequest,
    ) -> BoxFuture<'b, Result<HttpResponse, HttpError>>
    where
        'a: 'b,
        Self: 'b,
    {
        Box::pin(async move {
            // The `PUT` of an object, not of a part: it names no upload.
            let put = request.method().as_str() == "PUT" && request.uri().query().is_none();
            let answer = self.0.execute(request).await?;
            if !put {
                return Ok(answer);
            }
            let status = answer.status().as_u16();
            self.1.answered.lock().expect("answered").push(status);
            let lost = self.1.lose.lock().expect("lose").pop_front();
            match lost {
                None => Ok(answer),
                Some(Lost::ToAGateway) => {
                    let (mut parts, _) = answer.into_parts();
                    parts.status = reqwest::StatusCode::BAD_GATEWAY;
                    parts.headers.clear();
                    Ok(HttpResponse::from_parts(parts, Bytes::new().into()))
                }
                Some(Lost::InTime) => Err(HttpError::new(
                    HttpErrorKind::Timeout,
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "the answer was lost"),
                )),
            }
        })
    }
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_second_create_of_one_key_is_refused() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        bucket
            .files
            .put_bytes(&path, Bytes::from_static(b"one"))
            .await
            .expect("the first");
        let second = bucket
            .files
            .put_bytes(&path, Bytes::from_static(b"two"))
            .await;
        assert!(
            matches!(second, Err(StorageError::AlreadyExists(_))),
            "{second:?}"
        );
        assert_eq!(
            read(&bucket, &path, None).await,
            b"one",
            "the first is kept"
        );
    })
    .await;
}

/// The bucket took a new object and its answer was lost. Sent again, the create is
/// refused for the object the first made: that object is read, and being what was sent
/// (its length and its SHA-256) it is the write done, as it is not for another body.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_create_whose_answer_was_lost_is_settled_by_what_the_bucket_holds() {
    with_bucket(|bucket| async move {
        let answers = LosingAnswers::default();
        let files = S3Files::through(&bucket.config, answers.clone()).expect("the bucket");
        let files = FileBackend::S3(files);

        // The first request of a bucket may take longer than the client goes on sending a
        // create again (a simulator just started took 13 s): it is not the one that is
        // lost.
        let first = format!("blobs/{}", new_id());
        files
            .put_bytes(&first, Bytes::from_static(b"the first request"))
            .await
            .expect("a create is taken");
        drop(answers.take_answered());

        // A gateway's fault in the answer's place: the client sends the create again.
        let path = format!("blobs/{}", new_id());
        answers.lose_next(Lost::ToAGateway);
        files
            .put_bytes(&path, Bytes::from_static(b"sent once"))
            .await
            .expect("the bucket holds what was sent: the write is done");
        let answered = answers.take_answered();
        // The client sends a create again after a 429 as well, which R2 may answer one
        // that comes within a second of the first.
        assert!(
            matches!(&answered[..], [first, soon @ .., 412]
                if ok(*first) && soon.iter().all(|status| *status == 429)),
            "taken, then refused for the object it made: {answered:?}"
        );
        assert_eq!(read(&bucket, &path, None).await, b"sent once");

        // No answer in time: the client does not send a create again, and the write
        // fails. Whoever sends it again is answered by what the bucket holds.
        let path = format!("blobs/{}", new_id());
        answers.lose_next(Lost::InTime);
        let unanswered = files
            .put_bytes(&path, Bytes::from_static(b"sent twice"))
            .await;
        assert!(
            matches!(&unanswered, Err(error) if !matches!(error, StorageError::AlreadyExists(_))),
            "{unanswered:?}"
        );
        let other = files
            .put_bytes(&path, Bytes::from_static(b"other body"))
            .await;
        assert!(
            matches!(other, Err(StorageError::AlreadyExists(_))),
            "another body of the same length is not the write: {other:?}"
        );
        files
            .put_bytes(&path, Bytes::from_static(b"sent twice"))
            .await
            .expect("the same body is the write done");
        let answered = answers.take_answered();
        assert!(
            matches!(answered[..], [first, 412, 412] if ok(first)),
            "{answered:?}"
        );
        assert_eq!(read(&bucket, &path, None).await, b"sent twice");
    })
    .await;
}

/// Sixteen creates of one key at once, each of a body of its own and all of one
/// length: one wins, the others are refused, and the object is the winner's.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn sixteen_creates_of_one_key_at_once_make_the_object_of_one() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let creates = (0..16).map(|number| {
            let (bucket, path) = (Arc::clone(&bucket), path.clone());
            tokio::spawn(async move {
                let body = format!("the body of create {number:02}");
                let made = bucket
                    .files
                    .put_bytes(&path, Bytes::from(body.clone()))
                    .await;
                (made, body)
            })
        });
        let mut winners = Vec::new();
        for create in join_all(creates).await {
            match create.expect("a create") {
                (Ok(()), body) => winners.push(body),
                (Err(StorageError::AlreadyExists(_)), _) => {}
                (Err(error), _) => panic!("a create neither won nor was refused: {error}"),
            }
        }
        assert_eq!(winners.len(), 1, "exactly one create wins: {winners:?}");
        assert_eq!(read(&bucket, &path, None).await, winners[0].as_bytes());
    })
    .await;
}

/// Sixteen `PUT`s of one signed URL at once, each of a body of its own: the bucket
/// takes one, and the object is that one's. Every other is refused: for the object
/// there (412) or, as R2 at times answers some of them, for too many writes of one key
/// at once (429: R2 takes one write of a key a second).
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn sixteen_puts_of_one_signed_url_at_once_leave_the_body_of_one() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let signed = bucket
            .s3()
            .sign_new_object(&path, 14, "text/plain", SystemTime::now())
            .await
            .expect("signed");
        let puts = (0..16).map(|number| {
            let signed = signed.clone();
            tokio::spawn(async move {
                let body = format!("signed body {number:02}");
                (put(&signed, body.clone().into_bytes(), &[]).await.0, body)
            })
        });
        let answered: Vec<(u16, String)> = join_all(puts)
            .await
            .into_iter()
            .map(|put| put.expect("a PUT"))
            .collect();
        let statuses: Vec<u16> = answered.iter().map(|(status, _)| *status).collect();
        let taken: Vec<&String> = answered
            .iter()
            .filter_map(|(status, body)| ok(*status).then_some(body))
            .collect();
        assert_eq!(taken.len(), 1, "the bucket takes one: {statuses:?}");
        assert!(
            statuses
                .iter()
                .all(|status| ok(*status) || matches!(*status, 412 | 429)),
            "the others are refused, for the object there or as too many: {statuses:?}"
        );
        assert_eq!(read(&bucket, &path, None).await, taken[0].as_bytes());
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_signed_put_is_taken_once_and_only_at_its_length_and_type() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let signed = bucket
            .s3()
            .sign_new_object(&path, 5, "text/plain", SystemTime::now())
            .await
            .expect("signed");
        let (longer, _) = put(&signed, b"123456".to_vec(), &[]).await;
        assert!(!ok(longer), "another length is refused: {longer}");
        let (typed, _) = put(
            &signed,
            b"12345".to_vec(),
            &[("content-type", Some("image/png"))],
        )
        .await;
        assert!(!ok(typed), "another type is refused: {typed}");
        let (unconditional, _) = put(&signed, b"12345".to_vec(), &[("if-none-match", None)]).await;
        assert!(
            !ok(unconditional),
            "a PUT without If-None-Match is refused: {unconditional}"
        );
        assert_eq!(
            bucket.files.size(&path).await.expect("asked"),
            None,
            "nothing was taken"
        );

        let (first, _) = put(&signed, b"12345".to_vec(), &[]).await;
        assert!(ok(first), "the PUT signed is taken: {first}");
        // The commit's length check reads this.
        assert_eq!(bucket.files.size(&path).await.expect("asked"), Some(5));
        let (again, _) = put(&signed, b"abcde".to_vec(), &[]).await;
        assert_eq!(
            again, 412,
            "a second PUT of the URL is refused as the object is there"
        );
        assert_eq!(
            read(&bucket, &path, None).await,
            b"12345",
            "the first is kept"
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_signed_put_after_its_expiry_is_refused() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let ten_minutes_ago = SystemTime::now() - Duration::from_mins(10);
        let signed = bucket
            .s3()
            .sign_new_object(&path, 5, "text/plain", ten_minutes_ago)
            .await
            .expect("signed");
        let (status, _) = put(&signed, b"12345".to_vec(), &[]).await;
        assert!(!ok(status), "an expired URL is refused: {status}");
        assert_eq!(bucket.files.size(&path).await.expect("asked"), None);
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_signed_part_is_taken_only_at_its_length() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        let signed = bucket
            .s3()
            .sign_part(&path, &id, 1, 3, SystemTime::now())
            .await
            .expect("signed");
        let (longer, _) = put(&signed, b"1234".to_vec(), &[]).await;
        assert!(!ok(longer), "a part of another length is refused: {longer}");
        let (right, etag) = put(&signed, b"123".to_vec(), &[]).await;
        assert!(ok(right), "the part signed is taken: {right}");
        assert!(
            etag.is_some_and(|etag| !etag.is_empty()),
            "with an ETag the browser reads"
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn an_upload_in_parts_completes_to_its_length_and_is_read_by_ranges() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        let now = SystemTime::now();
        let mut etags = Vec::new();
        for (number, body) in [(1, vec![b'a'; PART]), (2, b"bbbbbbb".to_vec())] {
            let length = u64::try_from(body.len()).expect("a length");
            let signed = bucket
                .s3()
                .sign_part(&path, &id, number, length, now)
                .await
                .expect("signed");
            let (status, etag) = put(&signed, body, &[]).await;
            assert!(ok(status), "part {number} is taken: {status}");
            etags.push(etag.expect("an ETag"));
        }
        let part = u64::try_from(PART).expect("a length");
        bucket
            .s3()
            .complete_multipart_with_sizes(&path, &id, etags, Some(&[part, 7]))
            .await
            .expect("completed where no object is");
        assert_eq!(
            bucket.files.size(&path).await.expect("asked"),
            Some(part + 7)
        );
        // As the map tiles are read: a range across the parts.
        assert_eq!(
            read(&bucket, &path, Some(part - 2..part + 3)).await,
            b"aabbb"
        );
    })
    .await;
}

/// A commit that completed an upload and did not live to record its file is followed by
/// one that finds no upload. R2 names a part by its MD5, and the object by the MD5 of
/// those, `-` and their count: by that `ETag`, which the parts make in their order and
/// no others do, the server knows the object for the upload's.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_completed_upload_is_known_by_the_etag_its_parts_make() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        // Five MiB: the least R2 takes of a part that is not the last.
        let bodies = [vec![b'a'; PART / 2], b"tail".to_vec()];
        let sizes = bodies
            .each_ref()
            .map(|body| u64::try_from(body.len()).expect("a length"));
        let mut etags = Vec::new();
        for ((number, body), length) in (1..).zip(&bodies).zip(sizes) {
            let signed = bucket
                .s3()
                .sign_part(&path, &id, number, length, SystemTime::now())
                .await
                .expect("signed");
            let (status, etag) = put(&signed, body.clone(), &[]).await;
            assert!(ok(status), "part {number} is taken: {status}");
            let etag = etag.expect("an ETag");
            assert_eq!(etag.trim_matches('"'), md5_hex(body), "the part's MD5");
            etags.push(etag);
        }
        let complete = || {
            bucket
                .s3()
                .complete_multipart_with_sizes(&path, &id, etags.clone(), Some(&sizes))
        };
        complete().await.expect("completed where no object is");
        let again = complete().await;
        assert!(
            matches!(
                again,
                Err(StorageError::NotFound(_) | StorageError::AlreadyExists(_))
            ),
            "a second completion finds the upload gone, or the object there: {again:?}"
        );
        let made = etag_of(&bucket, &path).await;
        assert_eq!(S3Files::etag_of_parts(&etags).as_deref(), Some(&*made));
        let reversed: Vec<String> = etags.iter().rev().cloned().collect();
        assert_ne!(S3Files::etag_of_parts(&reversed).as_deref(), Some(&*made));
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn an_upload_in_parts_against_the_part_rules_is_refused_before_it_is_sent() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        let mib = 1024 * 1024;
        // R2 takes no part but the last that is shorter than the others.
        let refused = bucket
            .s3()
            .complete_multipart_with_sizes(
                &path,
                &id,
                vec!["\"a\"".to_owned(), "\"b\"".to_owned(), "\"c\"".to_owned()],
                Some(&[6 * mib, 5 * mib, 1]),
            )
            .await;
        assert!(
            matches!(refused, Err(StorageError::InvalidPart(_))),
            "{refused:?}"
        );
        assert_eq!(bucket.files.size(&path).await.expect("asked"), None);
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn a_completion_over_an_object_is_refused_and_the_object_kept() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        bucket
            .files
            .put_bytes(&path, Bytes::from_static(b"kept"))
            .await
            .expect("an object");
        let id = bucket.open_parts(&path).await;
        let signed = bucket
            .s3()
            .sign_part(&path, &id, 1, 3, SystemTime::now())
            .await
            .expect("signed");
        let (status, etag) = put(&signed, b"new".to_vec(), &[]).await;
        assert!(ok(status), "the part is taken: {status}");
        let completed = bucket
            .s3()
            .complete_multipart_with_sizes(&path, &id, vec![etag.expect("an ETag")], Some(&[3]))
            .await;
        assert!(
            matches!(completed, Err(StorageError::AlreadyExists(_))),
            "{completed:?}"
        );
        assert_eq!(read(&bucket, &path, None).await, b"kept");
        // The object is not the upload's: its ETag is not the one the part makes.
        let kept = etag_of(&bucket, &path).await;
        assert_ne!(
            S3Files::etag_of_parts(&[md5_hex(b"new")]).as_deref(),
            Some(&*kept)
        );
        // R2 ends an upload whose completion it refused; ending it again is no error.
        bucket
            .s3()
            .abort_multipart(&path, &id)
            .await
            .expect("an upload refused is ended, gone or not");
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn an_object_never_uploaded_is_not_found() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        assert_eq!(bucket.files.size(&path).await.expect("asked"), None);
        let opened = bucket.files.open(&path, None).await;
        assert!(
            matches!(opened, Err(StorageError::NotFound(_))),
            "{:?}",
            opened.err()
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn what_was_never_committed_is_swept_and_what_was_is_kept() {
    with_bucket(|bucket| async move {
        let committed = format!("blobs/{}", new_id());
        bucket
            .files
            .put_bytes(&committed, Bytes::from_static(b"file"))
            .await
            .expect("kept");
        let sent = format!("blobs/{}", new_id());
        let signed = bucket
            .s3()
            .sign_new_object(&sent, 4, "text/plain", SystemTime::now())
            .await
            .expect("signed");
        assert!(
            ok(put(&signed, b"sent".to_vec(), &[]).await.0),
            "sent, never committed"
        );
        let parts = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&parts).await;

        // What the sweep does with an upload never committed.
        bucket.files.delete(&sent).await.expect("removed");
        bucket
            .s3()
            .abort_multipart(&parts, &id)
            .await
            .expect("aborted");

        assert_eq!(bucket.files.size(&sent).await.expect("asked"), None);
        let late = bucket
            .s3()
            .put_part(&parts, &id, 0, vec![Bytes::from_static(b"late")])
            .await;
        assert!(late.is_err(), "an aborted upload takes no part");
        assert_eq!(bucket.files.size(&committed).await.expect("asked"), Some(4));
    })
    .await;
}

/// What the sweep has of an upload in parts left open is its key and when it was begun.
/// R2 lists it under another identifier than the one it gave, a new one each time, so
/// the identifier listed is no name of an upload; but it ends the upload it lists.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn uploads_in_parts_left_open_are_listed_by_key_and_ended_by_the_listed_identifier() {
    with_bucket(|bucket| async move {
        let before = SystemTime::now() - Duration::from_mins(5);
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        let elsewhere = Arc::new(self::bucket());
        let their_path = format!("blobs/{}", new_id());
        let other = elsewhere.open_parts(&their_path).await;

        let listed = bucket.s3().list_multipart_uploads().await.expect("listed");
        let [found] = &listed[..] else {
            panic!(
                "the one upload under the prefix is listed: {}",
                listed.len()
            );
        };
        assert_eq!(found.path, path, "by its key, without the prefix");
        let begun = found.initiated_at.expect("when it was begun");
        let since = before.duration_since(SystemTime::UNIX_EPOCH).expect("now");
        let since = i64::try_from(since.as_millis()).expect("a time");
        assert!(
            (since..since + 600_000).contains(&begun),
            "begun about now: {begun} after {since}"
        );

        // By the identifier listed, whatever it is: the upload takes no part afterwards
        // under the one that was given, and is listed no more.
        bucket
            .s3()
            .abort_multipart(&found.path, &found.upload_id)
            .await
            .expect("ended by the identifier listed");
        let late = bucket
            .s3()
            .put_part(&path, &id, 0, vec![Bytes::from_static(b"late")])
            .await;
        assert!(late.is_err(), "an ended upload takes no part");
        let listed = bucket.s3().list_multipart_uploads().await.expect("listed");
        assert!(listed.is_empty(), "listed no more: {}", listed.len());

        // The upload under the other prefix was never this one's to list or to end.
        let theirs = elsewhere
            .s3()
            .list_multipart_uploads()
            .await
            .expect("listed");
        assert_eq!(theirs.len(), 1, "the other prefix keeps its own");
        elsewhere
            .s3()
            .abort_multipart(&their_path, &other)
            .await
            .expect("ended");
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn listing_and_deleting_reach_the_objects_under_the_prefix() {
    with_bucket(|bucket| async move {
        let (one, two) = (format!("blobs/{}", new_id()), format!("blobs/{}", new_id()));
        for path in [&one, &two] {
            bucket
                .files
                .put_bytes(path, Bytes::from_static(b"x"))
                .await
                .expect("put");
        }
        let listed = |bucket: Arc<Bucket>| async move {
            let paths: Vec<String> = bucket
                .files
                .list()
                .map_ok(|object| object.path)
                .try_collect()
                .await
                .expect("listed");
            paths
        };
        // The same path under another prefix is another object, and nobody's here.
        let elsewhere = Arc::new(self::bucket());
        elsewhere
            .files
            .put_bytes(&one, Bytes::from_static(b"theirs"))
            .await
            .expect("put under the other prefix");
        let mut before = listed(Arc::clone(&bucket)).await;
        before.sort_unstable();
        let mut both = vec![one.clone(), two.clone()];
        both.sort_unstable();
        assert_eq!(before, both, "the two under the prefix, and no other");
        bucket.files.delete(&one).await.expect("deleted");
        assert_eq!(
            listed(Arc::clone(&bucket)).await,
            std::slice::from_ref(&two)
        );
        assert_eq!(
            listed(Arc::clone(&elsewhere)).await,
            std::slice::from_ref(&one),
            "the delete reached nothing of the other prefix"
        );
        assert_eq!(read(&elsewhere, &one, None).await, b"theirs");
        elsewhere.files.delete(&one).await.expect("deleted");
    })
    .await;
}

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn an_update_with_a_stale_etag_is_refused() {
    with_bucket(|bucket| async move {
        let config = &bucket.config;
        let scheme = if config.https { "https" } else { "http" };
        let store = AmazonS3Builder::new()
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
            .with_region("auto")
            .with_endpoint(format!("{scheme}://{}", config.endpoint))
            .with_allow_http(!config.https)
            .with_bucket_name(&config.bucket)
            .build()
            .expect("a store");
        let key = Path::from(format!(
            "{}/basemap/{}.pmtiles",
            config.key_prefix,
            new_id()
        ));
        let first = store
            .put(&key, PutPayload::from_static(b"one"))
            .await
            .expect("put");
        let stale = UpdateVersion {
            e_tag: Some("\"00000000000000000000000000000000\"".to_owned()),
            version: None,
        };
        let refused = store
            .put_opts(
                &key,
                PutPayload::from_static(b"two"),
                PutOptions::from(PutMode::Update(stale)),
            )
            .await;
        assert!(
            matches!(refused, Err(object_store::Error::Precondition { .. })),
            "a stale ETag is refused: {:?}",
            refused.err()
        );
        let fresh = UpdateVersion {
            e_tag: first.e_tag,
            version: None,
        };
        store
            .put_opts(
                &key,
                PutPayload::from_static(b"two"),
                PutOptions::from(PutMode::Update(fresh)),
            )
            .await
            .expect("the ETag read is taken");
        let got = store
            .get(&key)
            .await
            .expect("got")
            .bytes()
            .await
            .expect("bytes");
        assert_eq!(&got[..], b"two");
    })
    .await;
}
