//! What the S3 backend sends, against a bucket that answers as the test says: where its
//! own requests go, what a signed `PUT` asks for, and how a completion that met no answer
//! or answers slowly ends.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse as _, Response};
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};

use super::S3Files;
use super::multipart::completed_from;
use crate::config::S3Config;
use crate::storage::StorageError;

/// The `ETag`s of parts holding `a` and `b`, and of the object they complete into.
const PART_A: &str = "\"0cc175b9c0f1b6a831c399e269772661\"";
const PART_B: &str = "\"92eb5ffee6ae2fec3ad71c777531578f\"";
const PARTS_AB: &str = "\"96e024ba2074fe77e8e965ba43a704be-2\"";

/// How the bucket answers a completion.
#[derive(Clone, Copy)]
enum Completion {
    /// A fault of the store's: the request may be sent again.
    Fault,
    /// An object is at the key (`If-None-Match: *` fails).
    Taken,
    /// Completed, the answer coming after `seconds`, a space each second meanwhile as S3
    /// sends them.
    After { seconds: u64 },
}

/// A bucket that answers completions in turn and a `HEAD` with the object it holds.
struct FakeBucket {
    completions: Mutex<VecDeque<Completion>>,
    /// The length and `ETag` of the object at every key, if one is there.
    object: Option<(u64, &'static str)>,
}

async fn answer(State(bucket): State<Arc<FakeBucket>>, method: Method, uri: Uri) -> Response {
    let completing = method == Method::POST && uri.query().is_some_and(|q| q.contains("uploadId"));
    if completing {
        let next = bucket
            .completions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        return match next {
            Some(Completion::Fault) | None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            Some(Completion::Taken) => StatusCode::PRECONDITION_FAILED.into_response(),
            Some(Completion::After { seconds }) => {
                let ticks = futures_util::stream::unfold(0, move |tick| async move {
                    if tick > seconds {
                        return None;
                    }
                    if tick == seconds {
                        let done =
                            "<CompleteMultipartUploadResult></CompleteMultipartUploadResult>";
                        return Some((Ok::<_, Infallible>(Bytes::from(done)), tick + 1));
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    Some((Ok(Bytes::from_static(b" ")), tick + 1))
                });
                Response::new(Body::from_stream(ticks))
            }
        };
    }
    match (method, bucket.object) {
        (Method::HEAD, Some((length, etag))) => (
            [
                ("content-length", length.to_string()),
                ("etag", etag.to_owned()),
                ("last-modified", "Thu, 10 Dec 2026 12:00:00 GMT".to_owned()),
            ],
            vec![b'x'; usize::try_from(length).unwrap_or(0)],
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Starts `bucket` and returns the S3 backend of its address.
async fn serve(bucket: FakeBucket) -> S3Files {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = listener.local_addr().expect("an address");
    let app = Router::new().fallback(answer).with_state(Arc::new(bucket));
    tokio::spawn(async move { axum::serve(listener, app).await });
    S3Files::new(&S3Config {
        endpoint: address.to_string(),
        bucket: "bucket".to_owned(),
        access_key_id: "AKIDEXAMPLE".to_owned(),
        secret_access_key: "secret".to_owned(),
        region: "auto".to_owned(),
        ..S3Config::default()
    })
    .expect("a backend")
}

#[test]
fn a_completed_upload_is_known_by_the_etag_its_parts_make() {
    let parts = [PART_A.to_owned(), PART_B.to_owned()];
    assert!(completed_from(&parts, Some(PARTS_AB)));
    assert!(completed_from(
        &parts,
        Some("96E024BA2074FE77E8E965BA43A704BE-2")
    ));
    assert!(!completed_from(
        &parts,
        Some("\"96e024ba2074fe77e8e965ba43a704be-3\"")
    ));
    assert!(!completed_from(&parts, Some(PART_A)), "an object put whole");
    assert!(!completed_from(&parts, None));
    assert!(!completed_from(
        &["\"kms-managed\"".to_owned()],
        Some(PARTS_AB)
    ));
    // R2 answers an `UploadPart` with an `ETag` that is no MD5: the count is what tells.
    let opaque = [
        "\"eOfazk75aKgHmmdO2r\"".to_owned(),
        "\"MwPaJFRzLRcwKXUeQW\"".to_owned(),
    ];
    assert!(completed_from(
        &opaque,
        Some("\"8b0be7847da5564ae08e97af63b60885-2\"")
    ));
    assert!(!completed_from(
        &opaque,
        Some("\"8b0be7847da5564ae08e97af63b60885-3\"")
    ));
    assert!(!completed_from(
        &opaque,
        Some("\"827ccb0eea8a706c4c34a16891f84e7b\"")
    ));
}

/// A completion that met no answer and is then refused for an object at the key takes
/// that object for its own only by its `ETag`: one of the same length is another's.
#[tokio::test]
async fn a_completion_sent_again_takes_only_its_own_object() {
    let parts = vec![PART_A.to_owned(), PART_B.to_owned()];
    for (found, own) in [
        (PARTS_AB, true),
        ("\"1d9e64c4ab4f1b4c1ae3d0a5d1aa4f2b\"", false),
    ] {
        // R2's least part but the last, and a part of one byte.
        let first = 5 * 1024 * 1024;
        let files = serve(FakeBucket {
            completions: Mutex::new(VecDeque::from([Completion::Fault, Completion::Taken])),
            object: Some((first + 1, found)),
        })
        .await;
        let completed = files
            .complete_multipart_with_sizes("blobs/7abc", "upload", parts.clone(), Some(&[first, 1]))
            .await;
        if own {
            completed.expect("its own object");
        } else {
            assert!(
                matches!(completed, Err(StorageError::AlreadyExists(_))),
                "another's object of the same length: {completed:?}"
            );
        }
    }
}

/// A store that takes long to complete an upload, sending a space now and then as S3
/// does, is waited for: the completion is not cut at the 30 seconds a list is given.
#[tokio::test]
async fn a_completion_that_answers_slowly_is_waited_for() {
    let files = serve(FakeBucket {
        completions: Mutex::new(VecDeque::from([Completion::After { seconds: 32 }])),
        object: None,
    })
    .await;
    let parts = vec![PART_A.to_owned()];
    files
        .complete_multipart_with_sizes("blobs/7abc", "upload", parts, Some(&[1]))
        .await
        .expect("completed after 32 seconds");
}

/// With no region and no endpoint in the configuration, the store's own requests go
/// where the environment says (`AWS_DEFAULT_REGION`, `AWS_ENDPOINT`); the requests and
/// signatures the backend makes itself go and are scoped there too.
#[tokio::test]
async fn the_region_and_endpoint_of_the_environment_reach_every_request() {
    let from_env = AmazonS3Builder::new()
        .with_access_key_id("AKIDEXAMPLE")
        .with_secret_access_key("secret")
        .with_config(AmazonS3ConfigKey::DefaultRegion, "eu-west-1")
        .with_config(AmazonS3ConfigKey::Endpoint, "http://127.0.0.1:9");
    let config = S3Config {
        bucket: "bucket".to_owned(),
        public_url: "https://bucket.example".to_owned(),
        ..S3Config::default()
    };
    let files = S3Files::with_builder(from_env, &config).expect("a backend");
    let requests = format!("{:?}", files.requests);
    assert!(requests.contains("http://127.0.0.1:9/bucket"), "{requests}");
    assert!(requests.contains("eu-west-1"), "{requests}");
    let put = files
        .sign_new_object("blobs/7abc", 1, "text/plain", signed_at())
        .await
        .expect("signed");
    assert!(
        put.url.contains("%2Feu-west-1%2Fs3%2Faws4_request"),
        "{}",
        put.url
    );
}

/// A store whose writes ask for encryption (`server_side_encryption`) asks for it on a
/// signed `PUT` too: the URL signs the header and the browser is told to send it.
#[tokio::test]
async fn a_signed_put_asks_for_encryption_as_the_store_writes_do() {
    for encrypts in [false, true] {
        let files = S3Files::new(&S3Config {
            bucket: "bucket".to_owned(),
            region: "eu-west-1".to_owned(),
            access_key_id: "AKIDEXAMPLE".to_owned(),
            secret_access_key: "secret".to_owned(),
            public_url: "https://bucket.example".to_owned(),
            server_side_encryption: encrypts,
            ..S3Config::default()
        })
        .expect("a backend");
        let put = files
            .sign_new_object("blobs/7abc", 1, "text/plain", signed_at())
            .await
            .expect("signed");
        let asked = put
            .headers
            .iter()
            .any(|(name, value)| name == "x-amz-server-side-encryption" && value == "AES256");
        assert_eq!(asked, encrypts, "{:?}", put.headers);
        assert_eq!(
            put.url.contains("x-amz-server-side-encryption"),
            encrypts,
            "{}",
            put.url
        );
    }
}

#[tokio::test]
async fn a_signed_request_shown_carries_no_signature_or_key() {
    let files = S3Files::new(&S3Config {
        bucket: "bucket".to_owned(),
        region: "auto".to_owned(),
        access_key_id: "AKIDEXAMPLE".to_owned(),
        secret_access_key: "secret".to_owned(),
        public_url: "https://bucket.example".to_owned(),
        ..S3Config::default()
    })
    .expect("a backend");
    let put = files
        .sign_new_object("blobs/7abc", 1, "text/plain", signed_at())
        .await
        .expect("signed");
    let signature = put
        .url
        .split('&')
        .find_map(|pair| pair.strip_prefix("X-Amz-Signature="))
        .expect("a signature")
        .to_owned();
    let shown = format!("{put:?}");
    assert!(!shown.contains(&signature), "{shown}");
    assert!(!shown.contains("AKIDEXAMPLE"), "{shown}");
    assert!(shown.contains("X-Amz-Signature=<redacted>"), "{shown}");
    assert!(shown.contains("X-Amz-Credential=<redacted>"), "{shown}");
}

fn signed_at() -> SystemTime {
    UNIX_EPOCH + Duration::from_hours(490_380)
}
