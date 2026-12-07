//! WebDAV scale proofs, in a test binary of their own and one at a time: they measure
//! the resident memory of the process, which any test beside them would grow.
//!
//! Wave 25A scale proofs:
//! - 100k-member collection `PROPFIND Depth: 1` streamed in constant memory (O(1) RSS).
//! - 1 GiB streaming `PUT` (chunked, no `Content-Length`) and streaming `GET` in constant
//!   memory with exact SHA-256 verification.
//! - O(1) metadata `COPY` timing proof: 1 GiB `COPY` runs in O(1) like a 1 KiB `COPY`
//!   without copying blob bytes.

use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use futures_util::stream;
use fvoci_model::dav::DavTokenScope;
use reqwest::{Body, Method, StatusCode};
use serde_json::json;
use sha2::{Digest as _, Sha256};

use crate::common::Setup;
use crate::dav_client::{dav_send, issue_dav_token};

#[path = "api/common.rs"]
mod common;

#[path = "api/dav_client.rs"]
mod dav_client;

/// Held by each proof while it runs, so that none measures another's memory.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const MIB: usize = 1024 * 1024;
const MIB_I64: i64 = 1024 * 1024;
const MIB_U64: u64 = 1024 * 1024;

/// Reads current process `VmRSS` in bytes from `/proc/self/status` on Linux.
fn current_rss_bytes() -> u64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
            return kb.saturating_mul(1024);
        }
    }
    0
}

async fn seed_collection_members(ts: &crate::common::TestServer, token: &str, member_count: usize) {
    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            "/dav/personal/bigdir",
            Some(token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED,
        "MKCOL bigdir"
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/seed-empty.txt",
            Some(token),
            &[("content-length", "0")],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED,
        "seed empty blob"
    );
    let verified = ts
        .app
        .verify_dav_token(token, DavTokenScope::Dav, None)
        .await
        .expect("verify");
    let root = verified
        .app
        .store()
        .ensure_personal_root(&verified.user_id)
        .await
        .expect("root");
    let bigdir = verified
        .app
        .store()
        .resolve_dav_path(&root.id, &["bigdir"])
        .await
        .expect("resolve bigdir")
        .target
        .expect("bigdir node");
    let seed_blob_id = verified
        .app
        .store()
        .resolve_dav_path(&root.id, &["seed-empty.txt"])
        .await
        .expect("resolve seed")
        .target
        .expect("seed node")
        .blob_id
        .expect("empty blob id");

    verified
        .app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO dav_nodes \
             (id, org_id, root_kind, owner_id, parent_id, name, kind, blob_id, size, \
              content_type, etag, created_by, created_at, updated_at) \
             SELECT gen_random_uuid(), '{org}', 'personal', '{user}', '{parent}', \
                    'f-' || lpad(g::text, 6, '0') || '.txt', 'resource', '{blob}', 0, \
                    'text/plain', 'etag-' || g::text, '{user}', now(), now() \
             FROM generate_series(1, {member_count}) AS g",
            org = verified.org_id,
            user = verified.user_id,
            parent = bigdir.id,
            blob = seed_blob_id,
        ))
        .await
        .expect("bulk insert 100k dav_nodes");
}

#[tokio::test]
async fn propfind_depth_1_streams_100k_members_in_constant_memory() {
    let _alone = ALONE.lock().await;
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Scale 100k"})).await;
    let member_count: usize = 100_000;
    seed_collection_members(&ts, &tok.token, member_count).await;

    let rss_before = current_rss_bytes();
    let http = reqwest::Client::new();
    let cred = STANDARD.encode(format!("davuser:{}", tok.token));
    let resp = http
        .request(
            Method::from_bytes(b"PROPFIND").expect("PROPFIND"),
            format!("{}/dav/personal/bigdir/", ts.base_url),
        )
        .header("authorization", format!("Basic {cred}"))
        .header("depth", "1")
        .send()
        .await
        .expect("send 100k PROPFIND");
    assert_eq!(resp.status(), StatusCode::MULTI_STATUS, "100k PROPFIND 207");

    let (responses_seen, total_xml_bytes, rss_delta_mib) =
        count_streamed_propfind_responses(resp, rss_before).await;
    assert_eq!(
        responses_seen,
        member_count + 1,
        "must emit 1 collection + 100,000 members (total XML = {total_xml_bytes} B)"
    );
    assert!(
        total_xml_bytes > 32 * MIB_U64,
        "100k listing exceeds old 32 MiB whole-body cap ({total_xml_bytes} B)"
    );
    assert!(
        rss_delta_mib < 96,
        "100k PROPFIND peak RSS delta {rss_delta_mib} MiB must stay constant-memory (< 96 MiB)"
    );
    ts.teardown().await;
}

async fn count_streamed_propfind_responses(
    mut resp: reqwest::Response,
    rss_before: u64,
) -> (usize, u64, u64) {
    // Stream chunk-by-chunk counting `<D:response>` without buffering the whole XML body.
    let needle = b"<D:response>";
    let mut tail: Vec<u8> = Vec::new();
    let mut responses_seen = 0_usize;
    let mut total_xml_bytes = 0_u64;
    let mut peak_rss = rss_before;
    let mut chunk_idx = 0_usize;

    while let Some(chunk) = resp.chunk().await.expect("PROPFIND stream chunk") {
        total_xml_bytes += u64::try_from(chunk.len()).expect("len");
        tail.extend_from_slice(&chunk);
        let mut search_from = 0_usize;
        while let Some(pos) = tail[search_from..]
            .windows(needle.len())
            .position(|w| w == needle)
        {
            responses_seen += 1;
            search_from += pos + needle.len();
        }
        let keep_from = tail.len().saturating_sub(needle.len() - 1).max(search_from);
        tail.drain(..keep_from);
        chunk_idx += 1;
        if chunk_idx.is_multiple_of(128) {
            peak_rss = peak_rss.max(current_rss_bytes());
        }
    }
    peak_rss = peak_rss.max(current_rss_bytes());
    let rss_delta_mib = peak_rss.saturating_sub(rss_before) / MIB_U64;
    (responses_seen, total_xml_bytes, rss_delta_mib)
}

#[tokio::test]
async fn streaming_1gb_put_get_and_o1_copy_timing_proof() {
    let _alone = ALONE.lock().await;
    let ts = Setup::native()
        .configure(|c| {
            c.max_file_bytes = 2 * 1024 * MIB_I64;
            c.max_org_storage_bytes = 4 * 1024 * MIB_U64;
            c.max_pending_upload_bytes = 2 * 1024 * MIB_U64;
        })
        .start()
        .await
        .init_basic()
        .await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Scale 1GiB"})).await;

    let size_1gb: u64 = 1024 * MIB_U64;
    let template = Bytes::from(
        (0..MIB)
            .map(|i| u8::try_from((i.wrapping_mul(29) + 7) % 251).expect("byte"))
            .collect::<Vec<u8>>(),
    );
    let mut expected_hasher = Sha256::new();
    for _ in 0..1024_usize {
        expected_hasher.update(&template);
    }
    let expected_sha = expected_hasher.finalize();

    // Stream 1 GiB chunked PUT (no Content-Length) in constant memory.
    let rss_before = current_rss_bytes();
    let put_stream = stream::unfold((1024_usize, template), |(rem, tmpl)| async move {
        if rem == 0 {
            return None;
        }
        Some((Ok::<Bytes, std::io::Error>(tmpl.clone()), (rem - 1, tmpl)))
    });
    let http = reqwest::Client::new();
    let cred = STANDARD.encode(format!("davuser:{}", tok.token));
    let put_resp = http
        .put(format!("{}/dav/personal/one-gib.bin", ts.base_url))
        .header("authorization", format!("Basic {cred}"))
        .body(Body::wrap_stream(put_stream))
        .send()
        .await
        .expect("1 GiB chunked PUT");
    assert_eq!(put_resp.status(), StatusCode::CREATED, "1 GiB PUT 201");
    let rss_after_put = current_rss_bytes();

    // Stream 1 GiB GET verifying exact bytes & SHA-256 in constant memory.
    let mut get_resp = http
        .get(format!("{}/dav/personal/one-gib.bin", ts.base_url))
        .header("authorization", format!("Basic {cred}"))
        .send()
        .await
        .expect("1 GiB GET");
    assert_eq!(get_resp.status(), StatusCode::OK, "1 GiB GET 200");
    let mut got_hasher = Sha256::new();
    let mut got_len = 0_u64;
    let mut peak_rss = rss_after_put.max(rss_before);
    let mut chunks = 0_usize;
    while let Some(chunk) = get_resp.chunk().await.expect("1 GiB GET chunk") {
        got_len += u64::try_from(chunk.len()).expect("len");
        got_hasher.update(&chunk);
        chunks += 1;
        if chunks.is_multiple_of(256) {
            peak_rss = peak_rss.max(current_rss_bytes());
        }
    }
    peak_rss = peak_rss.max(current_rss_bytes());
    let rss_delta_mib = peak_rss.saturating_sub(rss_before) / MIB_U64;
    assert_eq!(got_len, size_1gb, "1 GiB exact byte length");
    assert_eq!(got_hasher.finalize(), expected_sha, "1 GiB exact SHA-256");
    assert!(
        rss_delta_mib < 96,
        "1 GiB PUT+GET peak RSS delta {rss_delta_mib} MiB must stay constant-memory (< 96 MiB)"
    );

    verify_o1_copy_timing(&ts.base_url, &tok.token).await;
    ts.teardown().await;
}

async fn verify_o1_copy_timing(base_url: &str, token: &str) {
    // O(1) metadata COPY timing proof: 1 GiB COPY vs 1 KiB COPY.
    assert_eq!(
        dav_send(
            base_url,
            "PUT",
            "/dav/personal/one-kib.bin",
            Some(token),
            &[],
            vec![0x5A_u8; 1024]
        )
        .await
        .status,
        StatusCode::CREATED,
        "1 KiB PUT"
    );
    let small_started = Instant::now();
    assert_eq!(
        dav_send(
            base_url,
            "COPY",
            "/dav/personal/one-kib.bin",
            Some(token),
            &[("destination", "/dav/personal/one-kib-copy.bin")],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED,
        "1 KiB COPY"
    );
    let small_elapsed = small_started.elapsed();

    let large_started = Instant::now();
    assert_eq!(
        dav_send(
            base_url,
            "COPY",
            "/dav/personal/one-gib.bin",
            Some(token),
            &[("destination", "/dav/personal/one-gib-copy.bin")],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED,
        "1 GiB COPY"
    );
    let large_elapsed = large_started.elapsed();

    // A 1 GiB data copy would take seconds; O(1) metadata COPY completes in milliseconds.
    assert!(
        large_elapsed.as_millis() < 500,
        "1 GiB COPY must be O(1) metadata (< 500 ms); got {large_elapsed:?} \
         (1 KiB COPY was {small_elapsed:?})"
    );
}
