//! Real client wire-sequence replays for Zotero `10.0.10`, `rclone` oCIS/TUS v1.0.0
//! (`v1.76.0`, including 200 MiB upload through a `< 100 MiB` request cap with strict
//! `10,485,760` B non-trailing S3 parts, 0-byte immediate commit, `X-HTTP-Method-Override`,
//! `409`/`460`/`423`/`DELETE` termination), and Finder `._*`/`.DS_Store` metadata quarantine.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::BLOB_PART_BYTES;
use fvoci_model::dav::DavTokenScope;
use reqwest::{Method, StatusCode};
use serde_json::json;
use sha2::{Digest as _, Sha256};

use crate::common::{Setup, TestServer};
use crate::dav_basic::{DavResp, dav_send, issue_dav_token};
use crate::fake_s3::FakeS3;
use crate::uploads::tus_checksum;

const MIB: usize = 1024 * 1024;
const MIB_I64: i64 = 1024 * 1024;
const MIB_U64: u64 = 1024 * 1024;

fn encode_tus_meta(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k} {}", STANDARD.encode(v.as_bytes())))
        .collect::<Vec<_>>()
        .join(",")
}

async fn send_abs(
    method: &str,
    abs_url: &str,
    token: &str,
    extra: &[(&str, &str)],
    body: Vec<u8>,
) -> DavResp {
    let http = reqwest::Client::new();
    let m = Method::from_bytes(method.as_bytes()).expect("valid method");
    let cred = STANDARD.encode(format!("davuser:{token}"));
    let mut req = http
        .request(m, abs_url)
        .header("authorization", format!("Basic {cred}"))
        .body(body);
    for &(k, v) in extra {
        req = req.header(k, v);
    }
    let resp = req.send().await.expect("send abs request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.bytes().await.expect("read body").to_vec();
    DavResp {
        status,
        headers,
        body,
    }
}

#[tokio::test]
async fn zotero_10_0_10_verify_and_sync_replay() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Zotero Desktop"})).await;

    // 1. OPTIONS on unmapped /zotero/ collection (Zotero 10.0.10 verifyServer step 1).
    let opts = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/zotero/",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(opts.status, StatusCode::OK, "OPTIONS /zotero/");
    let allow = opts.header("allow").expect("Allow header");
    for m in ["MKCOL", "PUT", "GET", "DELETE", "PROPFIND"] {
        assert!(allow.contains(m), "Allow missing {m}: {allow}");
    }

    // 2. PROPFIND Depth: 0 on missing /zotero/ -> 404, then MKCOL -> 201.
    let pf_missing = dav_send(
        &ts.base_url,
        "PROPFIND",
        "/dav/personal/zotero/",
        Some(&tok.token),
        &[("depth", "0")],
        vec![],
    )
    .await;
    assert_eq!(pf_missing.status, StatusCode::NOT_FOUND, "missing zotero/");
    let mk = dav_send(
        &ts.base_url,
        "MKCOL",
        "/dav/personal/zotero/",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(mk.status, StatusCode::CREATED, "MKCOL /zotero/");

    // 3. Zotero verifyServer probe: GET 404 -> PUT zotero-test-file.prop -> GET -> DELETE.
    let prop_path = "/dav/personal/zotero/zotero-test-file.prop";
    assert_eq!(
        dav_send(
            &ts.base_url,
            "GET",
            prop_path,
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::NOT_FOUND,
        "probe missing"
    );
    let probe_xml =
        b"<properties version=\"1\"><mtime>1700000000000</mtime><hash>abc</hash></properties>";
    let put_probe = dav_send(
        &ts.base_url,
        "PUT",
        prop_path,
        Some(&tok.token),
        &[("content-type", "application/octet-stream")],
        probe_xml.to_vec(),
    )
    .await;
    assert_eq!(put_probe.status, StatusCode::CREATED, "PUT probe");
    let got_probe = dav_send(
        &ts.base_url,
        "GET",
        prop_path,
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(got_probe.status, StatusCode::OK, "GET probe");
    assert_eq!(got_probe.body, probe_xml, "probe exact bytes");
    assert_eq!(
        dav_send(
            &ts.base_url,
            "DELETE",
            prop_path,
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "DELETE probe"
    );

    verify_zotero_attachment_sync(&ts, &tok.token).await;
    ts.teardown().await;
}

async fn verify_zotero_attachment_sync(ts: &TestServer, token: &str) {
    // 4. Attachment sync: upload <KEY>.zip and <KEY>.prop, list, read back.
    let zip_bytes = b"PK\x03\x04fake-zotero-attachment-zip-payload";
    let meta_bytes =
        b"<properties version=\"1\"><mtime>1700000001000</mtime><hash>deadbeef</hash></properties>";
    assert_eq!(
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/zotero/ABCDEF12.zip",
            Some(token),
            &[],
            zip_bytes.to_vec()
        )
        .await
        .status,
        StatusCode::CREATED,
        "PUT zip"
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/zotero/ABCDEF12.prop",
            Some(token),
            &[],
            meta_bytes.to_vec()
        )
        .await
        .status,
        StatusCode::CREATED,
        "PUT prop"
    );
    let list = dav_send(
        &ts.base_url,
        "PROPFIND",
        "/dav/personal/zotero/",
        Some(token),
        &[("depth", "1")],
        vec![],
    )
    .await;
    assert_eq!(list.status, StatusCode::MULTI_STATUS, "PROPFIND zotero/");
    let xml = list.text();
    assert!(
        xml.contains("ABCDEF12.zip") && xml.contains("ABCDEF12.prop"),
        "{xml}"
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "GET",
            "/dav/personal/zotero/ABCDEF12.zip",
            Some(token),
            &[],
            vec![]
        )
        .await
        .body,
        zip_bytes,
        "zip readback exact"
    );
}

#[tokio::test]
async fn rclone_ocis_tus_upload_200mb_strict_10mib_s3_parts_and_errors() {
    let fake_s3 = FakeS3::start().await;
    let ts = Setup::native()
        .s3(fake_s3.config())
        .configure(|c| {
            c.max_file_bytes = 512 * MIB_I64;
            c.max_org_storage_bytes = 2 * 1024 * MIB_U64;
            c.max_pending_upload_bytes = 512 * MIB_U64;
        })
        .start()
        .await
        .init_basic()
        .await;
    let tok = issue_dav_token(&ts.client, json!({"name": "rclone oCIS"})).await;

    // 1. OPTIONS discovery advertises TUS v1.0.0 extensions & Tus-Max-Size.
    let opts = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(opts.status, StatusCode::OK, "OPTIONS");
    assert_eq!(opts.header("tus-resumable"), Some("1.0.0"), "Tus-Resumable");
    assert_eq!(opts.header("tus-version"), Some("1.0.0"), "Tus-Version");
    let ext = opts.header("tus-extension").expect("Tus-Extension");
    for required in [
        "creation",
        "creation-with-upload",
        "checksum",
        "expiration",
        "termination",
    ] {
        assert!(
            ext.contains(required),
            "missing extension {required}: {ext}"
        );
    }
    assert_eq!(
        opts.header("tus-checksum-algorithm"),
        Some("sha256"),
        "Tus-Checksum-Algorithm"
    );
    assert!(
        opts.header("tus-max-size").is_some(),
        "Tus-Max-Size present"
    );

    // 2. 0-byte oCIS TUS POST commits immediately with zero S3 writes.
    let empty_meta = encode_tus_meta(&[
        ("filename", "empty.txt"),
        ("mtime", "1700000000"),
        ("filetype", "text/plain"),
    ]);
    let zero_post = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(&tok.token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "0"),
            ("upload-metadata", &empty_meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(zero_post.status, StatusCode::CREATED, "0-byte TUS POST 201");
    let zero_loc = zero_post.header("location").expect("absolute Location");
    assert!(
        zero_loc.starts_with(&ts.base_url),
        "Location must be absolute URL: {zero_loc}"
    );
    assert_eq!(
        fake_s3.counts().puts,
        0,
        "0-byte TUS writes zero S3 objects"
    );
    let zero_get = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/empty.txt",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(zero_get.status, StatusCode::OK, "0-byte GET 200");
    assert!(zero_get.body.is_empty(), "0-byte body empty");

    // 3. 200 MiB upload in 20 x 10 MiB chunks (< 100 MiB proxy cap) + exact SHA-256 + R2 parts.
    verify_200mb_tus_and_r2_parts(&ts, &fake_s3, &tok.token).await;

    // 4. Error & lifecycle semantics: 409 offset, 460 checksum, DELETE abort, 423 locked target.
    verify_tus_errors_and_locks(&ts, &tok.token).await;

    ts.teardown().await;
}

async fn verify_200mb_tus_and_r2_parts(ts: &TestServer, fake_s3: &FakeS3, token: &str) {
    let chunk_size = BLOB_PART_BYTES; // 10,485,760 B (< 100 MB proxy cap)
    let num_chunks = 20_usize;
    let total_bytes = u64::try_from(chunk_size * num_chunks).expect("total u64");
    assert!(
        chunk_size < 100 * MIB,
        "every TUS PATCH stays well below 100 MB proxy cap"
    );

    let meta = encode_tus_meta(&[
        ("filename", "dataset-200m.bin"),
        ("mtime", "1712345678"),
        ("filetype", "application/octet-stream"),
    ]);
    let create = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", &total_bytes.to_string()),
            ("upload-metadata", &meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(create.status, StatusCode::CREATED, "200 MiB TUS POST 201");
    let location = create.header("location").expect("Location").to_owned();
    assert!(
        location.starts_with(&format!("{}/dav/_tus/", ts.base_url)),
        "absolute _tus Location: {location}"
    );

    let mut expected_hasher = Sha256::new();
    let mut offset = 0_u64;
    for idx in 0..num_chunks {
        let fill = u8::try_from((idx * 17 + 3) % 251).expect("byte");
        let chunk = vec![fill; chunk_size];
        expected_hasher.update(&chunk);
        let cs = tus_checksum(&chunk);
        let off_str = offset.to_string();
        // Exercise X-HTTP-Method-Override: PATCH on chunk #1 (rclone overridePatchMethod).
        let (method, extra): (&str, Vec<(&str, &str)>) = if idx == 1 {
            (
                "POST",
                vec![
                    ("x-http-method-override", "PATCH"),
                    ("tus-resumable", "1.0.0"),
                    ("content-type", "application/offset+octet-stream"),
                    ("upload-offset", &off_str),
                    ("upload-checksum", &cs),
                ],
            )
        } else {
            (
                "PATCH",
                vec![
                    ("tus-resumable", "1.0.0"),
                    ("content-type", "application/offset+octet-stream"),
                    ("upload-offset", &off_str),
                    ("upload-checksum", &cs),
                ],
            )
        };
        let patched = send_abs(method, &location, token, &extra, chunk).await;
        assert_eq!(patched.status, StatusCode::NO_CONTENT, "chunk {idx} 204");
        offset += u64::try_from(chunk_size).expect("chunk u64");
        assert_eq!(
            patched.header("upload-offset"),
            Some(offset.to_string().as_str()),
            "offset advanced after chunk {idx}"
        );
    }

    let expected_sha = expected_hasher.finalize();
    verify_200mb_readback_and_r2_parts(ts, fake_s3, token, total_bytes, num_chunks, &expected_sha)
        .await;
}

async fn verify_200mb_readback_and_r2_parts(
    ts: &TestServer,
    fake_s3: &FakeS3,
    token: &str,
    total_bytes: u64,
    num_chunks: usize,
    expected_sha: &[u8],
) {
    // Stream GET back and check exact SHA-256 without duplicating 200 MiB unnecessarily.
    let http = reqwest::Client::new();
    let cred = STANDARD.encode(format!("davuser:{token}"));
    let mut get_resp = http
        .get(format!("{}/dav/personal/dataset-200m.bin", ts.base_url))
        .header("authorization", format!("Basic {cred}"))
        .send()
        .await
        .expect("GET 200 MiB");
    assert_eq!(get_resp.status(), StatusCode::OK, "GET 200 MiB 200");
    let mut got_hasher = Sha256::new();
    let mut got_len = 0_u64;
    while let Some(buf) = get_resp.chunk().await.expect("chunk") {
        got_len += u64::try_from(buf.len()).expect("len");
        got_hasher.update(&buf);
    }
    assert_eq!(got_len, total_bytes, "200 MiB exact length");
    assert_eq!(
        got_hasher.finalize().as_slice(),
        expected_sha,
        "200 MiB exact SHA-256"
    );

    let counts = fake_s3.counts();
    assert_eq!(counts.multipart_creates, 1, "single multipart upload");
    assert_eq!(counts.multipart_parts, num_chunks, "exactly 20 S3 parts");
    assert_eq!(counts.multipart_completes, 1, "completed multipart");
    assert_eq!(fake_s3.open_multipart_count(), 0, "no open multipart left");
    let key = fake_s3
        .recorded_multipart_keys()
        .into_iter()
        .find(|k| k.starts_with("blobs/"))
        .expect("stored blob key");
    let parts = fake_s3.recorded_part_sizes(&key).expect("recorded parts");
    assert_eq!(parts.len(), num_chunks, "20 recorded parts");
    assert!(
        parts.iter().all(|&sz| sz == BLOB_PART_BYTES),
        "every non-trailing S3 UploadPart must be strictly 10,485,760 B: {parts:?}"
    );
}

async fn verify_tus_errors_and_locks(ts: &TestServer, token: &str) {
    let meta = encode_tus_meta(&[("filename", "err-case.bin")]);
    let create = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "16"),
            ("upload-metadata", &meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(create.status, StatusCode::CREATED, "open err-case");
    let loc = create.header("location").expect("loc").to_owned();

    // Wrong offset -> 409.
    let bad_off = send_abs(
        "PATCH",
        &loc,
        token,
        &[
            ("tus-resumable", "1.0.0"),
            ("content-type", "application/offset+octet-stream"),
            ("upload-offset", "4"),
        ],
        b"abcd".to_vec(),
    )
    .await;
    assert_eq!(bad_off.status, StatusCode::CONFLICT, "offset mismatch 409");

    // Wrong SHA-256 checksum -> 460 without advancing offset.
    let wrong_cs = tus_checksum(b"different");
    let bad_cs = send_abs(
        "PATCH",
        &loc,
        token,
        &[
            ("tus-resumable", "1.0.0"),
            ("content-type", "application/offset+octet-stream"),
            ("upload-offset", "0"),
            ("upload-checksum", &wrong_cs),
        ],
        b"12345678".to_vec(),
    )
    .await;
    assert_eq!(bad_cs.status.as_u16(), 460, "bad checksum 460");

    let head = send_abs("HEAD", &loc, token, &[("tus-resumable", "1.0.0")], vec![]).await;
    assert_eq!(head.status, StatusCode::OK, "HEAD after 460");
    assert_eq!(head.header("upload-offset"), Some("0"), "offset unchanged");

    // DELETE terminates session -> 204, subsequent HEAD -> 404.
    let del = send_abs("DELETE", &loc, token, &[("tus-resumable", "1.0.0")], vec![]).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "DELETE TUS 204");
    let gone = send_abs("HEAD", &loc, token, &[("tus-resumable", "1.0.0")], vec![]).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "terminated -> 404");

    verify_tus_expiry_and_locks(ts, token).await;
}

async fn verify_tus_expiry_and_locks(ts: &TestServer, token: &str) {
    // Stale DAV TUS upload session is swept after expiry (and releases its quota).
    let stale_meta = encode_tus_meta(&[("filename", "stale-dav.bin")]);
    let stale = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "32"),
            ("upload-metadata", &stale_meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(stale.status, StatusCode::CREATED, "open stale DAV TUS");
    let stale_loc = stale.header("location").expect("stale loc").to_owned();
    let far_future = fvoci_server::auth::now_millis() + 24 * 60 * 60 * 1_000;
    let swept = ts
        .app
        .housekeeping()
        .clean_up_uploads(far_future)
        .await
        .expect("sweep stale DAV TUS");
    assert!(swept.removed >= 1, "expired DAV TUS must be swept");
    let swept_head = send_abs(
        "HEAD",
        &stale_loc,
        token,
        &[("tus-resumable", "1.0.0")],
        vec![],
    )
    .await;
    assert_eq!(swept_head.status, StatusCode::NOT_FOUND, "swept -> 404");

    // Locked target refuses TUS POST with 423 Locked.
    assert_eq!(
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/locked-tus.bin",
            Some(token),
            &[],
            b"v1".to_vec()
        )
        .await
        .status,
        StatusCode::CREATED,
        "seed locked target"
    );
    let lock_xml = br#"<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#;
    let locked = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/locked-tus.bin",
        Some(token),
        &[("depth", "0")],
        lock_xml.to_vec(),
    )
    .await;
    assert_eq!(locked.status, StatusCode::OK, "lock target");

    let locked_meta = encode_tus_meta(&[("filename", "locked-tus.bin")]);
    let refused = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "8"),
            ("upload-metadata", &locked_meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(refused.status, StatusCode::LOCKED, "locked TUS POST 423");
}

#[tokio::test]
async fn finder_appledouble_metadata_quarantined_from_library_items() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Finder Quarantine"})).await;

    for name in ["paper.pdf", "._paper.pdf", ".DS_Store", ".__appledouble"] {
        let put = dav_send(
            &ts.base_url,
            "PUT",
            &format!("/dav/personal/{name}"),
            Some(&tok.token),
            &[],
            b"finder-meta".to_vec(),
        )
        .await;
        assert_eq!(put.status, StatusCode::CREATED, "PUT {name}");
    }
    let pf = dav_send(
        &ts.base_url,
        "PROPFIND",
        "/dav/personal/",
        Some(&tok.token),
        &[("depth", "1")],
        vec![],
    )
    .await;
    assert_eq!(pf.status, StatusCode::MULTI_STATUS, "PROPFIND sees junk");
    assert!(pf.text().contains("._paper.pdf"), "Finder sees ._paper.pdf");
    assert!(pf.text().contains(".DS_Store"), "Finder sees .DS_Store");

    let verified = ts
        .app
        .verify_dav_token(&tok.token, DavTokenScope::Dav, None)
        .await
        .expect("verify token");
    let root = verified
        .app
        .store()
        .ensure_personal_root(&verified.user_id)
        .await
        .expect("personal root");
    let resolved = verified
        .app
        .store()
        .resolve_dav_path(&root.id, &["._paper.pdf"])
        .await
        .expect("resolve ._paper.pdf");
    let junk = resolved.target.expect("._paper.pdf node");
    assert!(
        junk.is_metadata_hidden,
        "._paper.pdf must be marked is_metadata_hidden"
    );

    // The same item of the owner's own space takes the visible file, not the Finder one.
    let paper = verified
        .app
        .store()
        .resolve_dav_path(&root.id, &["paper.pdf"])
        .await
        .expect("resolve paper.pdf")
        .target
        .expect("paper.pdf node");
    let insert = |key: &str, node_id: &str| {
        format!(
            "INSERT INTO library_items \
             (org_id, owner_id, library_id, item_key, dav_node_id, title, created_at, \
             updated_at) VALUES ('{}', '{}', 'users/1', '{key}', '{node_id}', 'paper', now(), \
             now())",
            verified.org_id, verified.user_id
        )
    };
    let store = verified.app.store();
    let err = store
        .execute_unchecked(&insert("ABCDEF12", &junk.id))
        .await
        .expect_err("metadata-hidden dav_node must not enter library_items");
    assert!(
        err.to_string()
            .contains("the file of a library item is a resource of its own space"),
        "expected the library item trigger, got: {err}"
    );
    store
        .execute_unchecked(&insert("ABCDEF13", &paper.id))
        .await
        .expect("a visible file of the own space backs a library item");
    ts.teardown().await;
}

/// A client's modification time is kept while it can be told as a date (`jiff`, up to
/// 9999-12-30T22:00Z), and dropped past it: the file then dates from its upload. Times
/// this late are given in ms: from 10^11 on, a number is read as ms, not seconds.
#[tokio::test]
async fn tus_keeps_a_client_mtime_only_while_it_is_a_date() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "mtimes"})).await;
    let base = &ts.base_url;
    for (name, mtime, kept) in [
        ("in.bin", "253402128000000", true),
        ("past.bin", "253402214400000", false),
    ] {
        let meta = encode_tus_meta(&[("filename", name), ("mtime", mtime)]);
        let headers = [
            ("tus-resumable", "1.0.0"),
            ("upload-length", "0"),
            ("upload-metadata", meta.as_str()),
        ];
        let made = dav_send(
            base,
            "POST",
            "/dav/personal/",
            Some(&tok.token),
            &headers,
            vec![],
        );
        assert_eq!(made.await.status, StatusCode::CREATED, "{name}");
        let path = format!("/dav/personal/{name}");
        let depth = [("depth", "0")];
        let props = dav_send(base, "PROPFIND", &path, Some(&tok.token), &depth, vec![]).await;
        assert_eq!(props.status, StatusCode::MULTI_STATUS, "{name}");
        let dated = props.text().contains("Thu, 30 Dec 9999 00:00:00 GMT");
        assert_eq!(dated, kept, "{name}: {}", props.text());
        assert!(props.text().contains("getlastmodified"), "{name}");
    }
    ts.teardown().await;
}
