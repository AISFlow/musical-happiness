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
//! wrote, a test that fails too. `cargo xtask r2-simulator` runs them on Cloudflare's local
//! R2 (Wrangler's `experimental_s3_credentials`, which may change), except those that name
//! what the simulator does not do (`UNSIMULATED` there). A simulator passing is not R2
//! passing: only a run on the real bucket says that R2 holds these.
//!
//! Nothing here prints a signed URL, or a key: a failure says what was answered.

use std::ops::Range;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures_util::{FutureExt as _, TryStreamExt as _};
use fvoci_model::new_id;
use fvoci_server::config::S3Config;
use fvoci_server::storage::{FileBackend, S3Files, SignedRequest, StorageError};
use object_store::aws::AmazonS3Builder;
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

#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see the module documentation)"]
async fn uploads_in_parts_left_open_are_listed_for_the_sweep() {
    with_bucket(|bucket| async move {
        let path = format!("blobs/{}", new_id());
        let id = bucket.open_parts(&path).await;
        let open = bucket.s3().list_multipart_uploads().await.expect("listed");
        assert!(
            open.iter()
                .any(|upload| upload.path == path && upload.upload_id == id),
            "the upload is listed under the prefix"
        );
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
        let before = listed(Arc::clone(&bucket)).await;
        assert!(
            before.contains(&one) && before.contains(&two),
            "both are listed"
        );
        bucket.files.delete(&one).await.expect("deleted");
        let after = listed(Arc::clone(&bucket)).await;
        assert!(
            !after.contains(&one) && after.contains(&two),
            "the one deleted is gone"
        );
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
