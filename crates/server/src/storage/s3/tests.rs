//! What the S3 backend sends, against a bucket that answers as the test says: where its
//! own requests go, what a signed `PUT` asks for, how a completion that met no answer or
//! answers slowly ends, and how a create the store took but answered with a fault does.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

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

/// How the bucket answers the `PUT` of an object.
#[derive(Clone, Copy)]
enum Put {
    /// A fault of the store's, which may have taken the object all the same.
    Fault,
    /// An object is at the key (`If-None-Match: *` fails).
    Taken,
}

/// A bucket that answers completions and `PUT`s in turn, a `HEAD` with the object it
/// holds and a `GET` with its bytes, speaking HTTP/1.1 itself (the storage layer names
/// no HTTP crate), one request to a connection.
#[derive(Default)]
struct FakeBucket {
    completions: Mutex<VecDeque<Completion>>,
    /// The length and `ETag` of the object at every key, if one is there.
    object: Option<(u64, &'static str)>,
    puts: Mutex<VecDeque<Put>>,
    /// The bytes of the object at every key, if a `GET` finds one.
    stored: Option<&'static [u8]>,
}

/// Reads a request of `stream`, its body read and dropped: its method and its target.
async fn request_of(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut read = Vec::new();
    let mut buffer = [0_u8; 4096];
    let head_ends = loop {
        let count = stream
            .read(&mut buffer)
            .await
            .ok()
            .filter(|&count| count > 0)?;
        read.extend_from_slice(buffer.get(..count)?);
        if let Some(at) = read.windows(4).position(|four| four == b"\r\n\r\n") {
            break at.saturating_add(4);
        }
    };
    let head = String::from_utf8_lossy(read.get(..head_ends)?).into_owned();
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = read.len().saturating_sub(head_ends);
    while body < length {
        let count = stream
            .read(&mut buffer)
            .await
            .ok()
            .filter(|&count| count > 0)?;
        body = body.saturating_add(count);
    }
    let mut words = head.split_whitespace();
    Some((words.next()?.to_owned(), words.next()?.to_owned()))
}

async fn answer(bucket: &FakeBucket, stream: &mut TcpStream) -> std::io::Result<()> {
    let Some((method, target)) = request_of(stream).await else {
        return Ok(());
    };
    let plain = |status: &str| {
        format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
    };
    if method == "POST" && target.contains("uploadId") {
        let next = bucket
            .completions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        return match next {
            Some(Completion::Fault) | None => {
                stream
                    .write_all(plain("500 Internal Server Error").as_bytes())
                    .await
            }
            Some(Completion::Taken) => {
                stream
                    .write_all(plain("412 Precondition Failed").as_bytes())
                    .await
            }
            Some(Completion::After { seconds }) => {
                // No length: the answer ends when the connection does.
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")
                    .await?;
                for _ in 0..seconds {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    stream.write_all(b" ").await?;
                }
                stream
                    .write_all(b"<CompleteMultipartUploadResult></CompleteMultipartUploadResult>")
                    .await
            }
        };
    }
    if method == "PUT" {
        let next = bucket
            .puts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        let status = match next {
            Some(Put::Taken) => "412 Precondition Failed",
            Some(Put::Fault) | None => "500 Internal Server Error",
        };
        return stream.write_all(plain(status).as_bytes()).await;
    }
    if let ("GET", Some(stored)) = (method.as_str(), bucket.stored) {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"stored\"\r\n\
             last-modified: Thu, 10 Dec 2026 12:00:00 GMT\r\nconnection: close\r\n\r\n",
            stored.len()
        );
        stream.write_all(head.as_bytes()).await?;
        return stream.write_all(stored).await;
    }
    let answer = match (method.as_str(), bucket.object) {
        ("HEAD", Some((length, etag))) => format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\netag: {etag}\r\n\
             last-modified: Thu, 10 Dec 2026 12:00:00 GMT\r\nconnection: close\r\n\r\n"
        ),
        _ => plain("404 Not Found"),
    };
    stream.write_all(answer.as_bytes()).await
}

/// Starts `bucket` and returns the S3 backend of its address.
async fn serve(bucket: FakeBucket) -> S3Files {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = listener.local_addr().expect("an address");
    let bucket = Arc::new(bucket);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let bucket = Arc::clone(&bucket);
            tokio::spawn(async move {
                // A client that went away is no failure of the test's.
                let _ = answer(&bucket, &mut stream).await;
                let _ = stream.shutdown().await;
            });
        }
    });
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
    // Parts whose `ETag`s are no MD5s prove nothing: the count and the length of an
    // object are those of another upload's as well.
    let opaque = [
        "\"eOfazk75aKgHmmdO2r\"".to_owned(),
        "\"MwPaJFRzLRcwKXUeQW\"".to_owned(),
    ];
    assert_eq!(S3Files::etag_of_parts(&opaque), None);
    assert!(!completed_from(
        &opaque,
        Some("\"8b0be7847da5564ae08e97af63b60885-2\"")
    ));
    assert_eq!(
        S3Files::etag_of_parts(&parts).as_deref(),
        Some(PARTS_AB.trim_matches('"'))
    );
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
            ..FakeBucket::default()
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

/// The store took a create and answered it with a fault; the request sent again is
/// refused for the object the first one made. That object, read back and found to be
/// the bytes sent, is the write done; one of other bytes, of the same length or not, is
/// another's, kept and refused.
#[tokio::test]
async fn a_create_refused_for_the_object_it_made_itself_is_the_write_done() {
    for (stored, own) in [(&b"sent"[..], true), (b"else", false), (b"longer", false)] {
        let files = serve(FakeBucket {
            puts: Mutex::new(VecDeque::from([Put::Fault, Put::Taken])),
            stored: Some(stored),
            ..FakeBucket::default()
        })
        .await;
        let put = files
            .put_bytes("blobs/7abc", Bytes::from_static(b"sent"))
            .await;
        if own {
            put.expect("the object it made");
        } else {
            assert!(
                matches!(put, Err(StorageError::AlreadyExists(_))),
                "an object of other bytes: {put:?}"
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
        ..FakeBucket::default()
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
