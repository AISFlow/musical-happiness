//! Read-only WebDAV device tokens: enforces read-only at a single choke point so
//! `OPTIONS`, `GET`, `HEAD`, and `PROPFIND` succeed while every write method, tus upload
//! method (including `HEAD` on an upload), and unknown method is refused with 403 and
//! `token_scope_insufficient`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::dav::DavToken;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TestServer};
use crate::dav_client::{DavResp, dav_send, issue_dav_token};

struct RefusedCase<'a> {
    method: &'a str,
    path: &'a str,
    headers: Vec<(&'a str, &'a str)>,
    body: Vec<u8>,
}

fn assert_read_only_forbidden(resp: &DavResp, method: &str, path: &str) {
    let label = format!("{method} {path}");
    assert_eq!(
        resp.status,
        StatusCode::FORBIDDEN,
        "{label}: expected 403, got {} ({})",
        resp.status,
        resp.text()
    );
    // HTTP HEAD responses carry no message body (RFC 9110 §9.3.2); verify the problem
    // content-type header on HEAD and the structured JSON reason on every other method.
    if method == "HEAD" {
        assert!(
            resp.body.is_empty(),
            "{label}: HEAD response must have empty body"
        );
        assert!(
            resp.header("content-type")
                .is_some_and(|ct| ct.contains("application/problem+json")),
            "{label}: expected problem+json content-type, got {:?}",
            resp.header("content-type")
        );
        return;
    }
    let body: Value = serde_json::from_slice(&resp.body).unwrap_or_else(|e| {
        panic!(
            "{label}: expected JSON problem body, got {:?}: {e}",
            resp.text()
        )
    });
    assert_eq!(
        body["reason"], "token_scope_insufficient",
        "{label}: unexpected reason in {body}"
    );
}

async fn run_refused_cases(base_url: &str, reader_secret: &str, cases: Vec<RefusedCase<'_>>) {
    for case in cases {
        let resp = dav_send(
            base_url,
            case.method,
            case.path,
            Some(reader_secret),
            &case.headers,
            case.body,
        )
        .await;
        assert_read_only_forbidden(&resp, case.method, case.path);
    }
}

async fn seed_file_and_tus_upload(ts: &TestServer, writer_secret: &str) -> (String, String) {
    let put = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/existing.txt",
        Some(writer_secret),
        &[("content-type", "text/plain")],
        b"original bytes".to_vec(),
    )
    .await;
    assert_eq!(put.status, StatusCode::CREATED, "seed PUT file");

    let filename_b64 = STANDARD.encode("upload.bin");
    let upload_meta = format!("filename {filename_b64}");
    let tus_create = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(writer_secret),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "10"),
            ("upload-metadata", &upload_meta),
        ],
        vec![],
    )
    .await;
    assert_eq!(tus_create.status, StatusCode::CREATED, "seed TUS create");
    let tus_location = tus_create
        .header("location")
        .expect("tus location header")
        .to_owned();
    let tus_path = tus_location
        .strip_prefix(&ts.base_url)
        .expect("tus location under base_url")
        .to_owned();
    (tus_path, upload_meta)
}

async fn verify_allowed_read_methods(base_url: &str, reader_secret: &str) {
    let opts = dav_send(
        base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(reader_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(opts.status, StatusCode::OK, "OPTIONS");
    assert_eq!(
        opts.header("allow"),
        Some("OPTIONS, GET, HEAD, PROPFIND"),
        "read-only OPTIONS advertises only read methods"
    );
    assert_eq!(
        opts.header("tus-resumable"),
        None,
        "read-only OPTIONS omits TUS upload headers"
    );

    let get = dav_send(
        base_url,
        "GET",
        "/dav/personal/existing.txt",
        Some(reader_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get.status, StatusCode::OK, "GET");
    assert_eq!(get.body, b"original bytes", "GET returns seeded bytes");

    let head = dav_send(
        base_url,
        "HEAD",
        "/dav/personal/existing.txt",
        Some(reader_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(head.status, StatusCode::OK, "HEAD");

    let propfind = dav_send(
        base_url,
        "PROPFIND",
        "/dav/personal/",
        Some(reader_secret),
        &[("depth", "1")],
        vec![],
    )
    .await;
    assert_eq!(propfind.status, StatusCode::MULTI_STATUS, "PROPFIND");
}

async fn verify_refused_dav_methods(base_url: &str, reader_secret: &str) {
    let dest = format!("{base_url}/dav/personal/copied.txt");
    let cases = vec![
        RefusedCase {
            method: "PUT",
            path: "/dav/personal/existing.txt",
            headers: vec![],
            body: b"overwrite".to_vec(),
        },
        RefusedCase {
            method: "DELETE",
            path: "/dav/personal/existing.txt",
            headers: vec![],
            body: vec![],
        },
        RefusedCase {
            method: "MKCOL",
            path: "/dav/personal/new-dir",
            headers: vec![],
            body: vec![],
        },
        RefusedCase {
            method: "COPY",
            path: "/dav/personal/existing.txt",
            headers: vec![("destination", dest.as_str())],
            body: vec![],
        },
        RefusedCase {
            method: "MOVE",
            path: "/dav/personal/existing.txt",
            headers: vec![("destination", dest.as_str())],
            body: vec![],
        },
        RefusedCase {
            method: "PROPPATCH",
            path: "/dav/personal/existing.txt",
            headers: vec![("content-type", "application/xml")],
            body: br#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><D:displayname>hacked</D:displayname></D:prop></D:set></D:propertyupdate>"#.to_vec(),
        },
        RefusedCase {
            method: "LOCK",
            path: "/dav/personal/existing.txt",
            headers: vec![("content-type", "application/xml")],
            body: br#"<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#.to_vec(),
        },
        RefusedCase {
            method: "UNLOCK",
            path: "/dav/personal/existing.txt",
            headers: vec![(
                "lock-token",
                "<urn:uuid:00000000-0000-0000-0000-000000000001>",
            )],
            body: vec![],
        },
    ];
    run_refused_cases(base_url, reader_secret, cases).await;
}

async fn verify_refused_tus_and_unknown_methods(
    base_url: &str,
    reader_secret: &str,
    tus_path: &str,
    upload_meta: &str,
) {
    let cases = vec![
        RefusedCase {
            method: "POST",
            path: "/dav/personal/",
            headers: vec![
                ("tus-resumable", "1.0.0"),
                ("upload-length", "4"),
                ("upload-metadata", upload_meta),
            ],
            body: vec![],
        },
        RefusedCase {
            method: "POST",
            path: tus_path,
            headers: vec![
                ("tus-resumable", "1.0.0"),
                ("x-http-method-override", "PATCH"),
                ("upload-offset", "0"),
                ("content-type", "application/offset+octet-stream"),
            ],
            body: b"1234".to_vec(),
        },
        RefusedCase {
            method: "PATCH",
            path: tus_path,
            headers: vec![
                ("tus-resumable", "1.0.0"),
                ("upload-offset", "0"),
                ("content-type", "application/offset+octet-stream"),
            ],
            body: b"1234".to_vec(),
        },
        RefusedCase {
            method: "HEAD",
            path: tus_path,
            headers: vec![("tus-resumable", "1.0.0")],
            body: vec![],
        },
        RefusedCase {
            method: "DELETE",
            path: tus_path,
            headers: vec![("tus-resumable", "1.0.0")],
            body: vec![],
        },
        RefusedCase {
            method: "MKACTIVITY",
            path: "/dav/personal/",
            headers: vec![],
            body: vec![],
        },
        RefusedCase {
            method: "TRACE",
            path: "/dav/personal/",
            headers: vec![],
            body: vec![],
        },
        RefusedCase {
            method: "FOOBAR",
            path: "/dav/personal/existing.txt",
            headers: vec![],
            body: vec![],
        },
    ];
    run_refused_cases(base_url, reader_secret, cases).await;

    // OPTIONS on an upload URL with a read-only token must only advertise OPTIONS
    // (never GET, HEAD, or PROPFIND, which this upload route refuses with 403).
    let ro_tus_opts = dav_send(
        base_url,
        "OPTIONS",
        tus_path,
        Some(reader_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(ro_tus_opts.status, StatusCode::OK, "OPTIONS {tus_path}");
    assert_eq!(
        ro_tus_opts.header("allow"),
        Some("OPTIONS"),
        "read-only OPTIONS on TUS upload URL must only advertise OPTIONS"
    );
    assert_eq!(
        ro_tus_opts.header("tus-resumable"),
        None,
        "read-only OPTIONS on TUS upload URL omits Tus-Resumable"
    );
}

async fn verify_read_write_unchanged(
    base_url: &str,
    writer_secret: &str,
    reader_secret: &str,
    tus_path: &str,
) {
    let still_there = dav_send(
        base_url,
        "GET",
        "/dav/personal/existing.txt",
        Some(reader_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(still_there.status, StatusCode::OK, "seeded file remains");
    assert_eq!(
        still_there.body, b"original bytes",
        "seeded file bytes unchanged"
    );

    let tus_head = dav_send(
        base_url,
        "HEAD",
        tus_path,
        Some(writer_secret),
        &[("tus-resumable", "1.0.0")],
        vec![],
    )
    .await;
    assert_eq!(
        tus_head.status,
        StatusCode::OK,
        "RW token can HEAD tus upload"
    );

    let tus_del = dav_send(
        base_url,
        "DELETE",
        tus_path,
        Some(writer_secret),
        &[("tus-resumable", "1.0.0")],
        vec![],
    )
    .await;
    assert_eq!(
        tus_del.status,
        StatusCode::NO_CONTENT,
        "RW token can DELETE tus upload"
    );

    let mkcol = dav_send(
        base_url,
        "MKCOL",
        "/dav/personal/rw-dir",
        Some(writer_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(mkcol.status, StatusCode::CREATED, "RW token can MKCOL");

    let del = dav_send(
        base_url,
        "DELETE",
        "/dav/personal/existing.txt",
        Some(writer_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "RW token can DELETE");

    let unknown = dav_send(
        base_url,
        "FOOBAR",
        "/dav/personal/",
        Some(writer_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        unknown.status,
        StatusCode::METHOD_NOT_ALLOWED,
        "RW token gets 405 on unknown method"
    );

    let rw_tus_opts = dav_send(
        base_url,
        "OPTIONS",
        tus_path,
        Some(writer_secret),
        &[],
        vec![],
    )
    .await;
    assert_eq!(rw_tus_opts.status, StatusCode::OK, "RW OPTIONS {tus_path}");
    assert_eq!(
        rw_tus_opts.header("allow"),
        Some("OPTIONS, HEAD, PATCH, DELETE"),
        "read-write OPTIONS on TUS upload URL advertises upload methods"
    );
    assert_eq!(
        rw_tus_opts.header("tus-resumable"),
        Some("1.0.0"),
        "read-write OPTIONS on TUS upload URL advertises Tus-Resumable"
    );
}

/// Walks every HTTP/WebDAV/TUS/unknown method with a read-only token, verifying all read
/// methods pass, all non-read methods get 403 with `token_scope_insufficient`, and a
/// default read-write token remains unchanged.
#[tokio::test]
async fn read_only_dav_token_allows_reads_and_refuses_every_write_tus_and_unknown_method() {
    let ts = Setup::native().start().await.init_basic().await;

    let writer_resp = ts
        .client
        .post("/users/me/dav-tokens", &json!({"name": "Default RW"}))
        .await;
    writer_resp.check_created();
    let writer_json: Value = writer_resp.value();
    assert_eq!(writer_json["davToken"]["access"], "read_write");
    let writer_secret = writer_json["token"]
        .as_str()
        .expect("writer token secret")
        .to_owned();

    let (tus_path, upload_meta) = seed_file_and_tus_upload(&ts, &writer_secret).await;

    let reader_resp = ts
        .client
        .post(
            "/users/me/dav-tokens",
            &json!({"name": "Backup Viewer", "access": "read_only"}),
        )
        .await;
    reader_resp.check_created();
    let reader_json: Value = reader_resp.value();
    assert_eq!(reader_json["davToken"]["access"], "read_only");
    let reader_secret = reader_json["token"]
        .as_str()
        .expect("reader token secret")
        .to_owned();
    let reader_id = reader_json["davToken"]["id"]
        .as_str()
        .expect("reader token id")
        .to_owned();

    let listed: Vec<Value> = ts.client.get("/users/me/dav-tokens").await.ok_json();
    let listed_reader = listed
        .iter()
        .find(|t| t["id"] == reader_id)
        .expect("reader token listed");
    assert_eq!(listed_reader["access"], "read_only");
    let _: Vec<DavToken> = ts.client.get("/users/me/dav-tokens").await.ok_json();

    verify_allowed_read_methods(&ts.base_url, &reader_secret).await;
    verify_refused_dav_methods(&ts.base_url, &reader_secret).await;
    verify_refused_tus_and_unknown_methods(&ts.base_url, &reader_secret, &tus_path, &upload_meta)
        .await;
    verify_read_write_unchanged(&ts.base_url, &writer_secret, &reader_secret, &tus_path).await;

    // Explicit `expiresInDays` omitted still yields no expiry (`expiresAt: None`).
    let no_exp = issue_dav_token(&ts.client, json!({"name": "No Expiry"})).await;
    assert_eq!(no_exp.dav_token.expires_at, None);

    ts.teardown().await;
}
