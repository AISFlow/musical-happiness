//! A WebDAV client of the tests: requests authenticated with a device token (HTTP Basic),
//! and the device tokens they issue through the session API.
#![allow(
    dead_code,
    reason = "a shared helper module; each test target uses a different part of it"
)]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::dav::IssuedDavToken;
use reqwest::{Method, StatusCode};

use crate::common::Client;

/// Raw HTTP response from a WebDAV request.
pub(crate) struct DavResp {
    pub(crate) status: StatusCode,
    pub(crate) headers: reqwest::header::HeaderMap,
    pub(crate) body: Vec<u8>,
}

impl DavResp {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// Issues a WebDAV device token via the session REST API.
pub(crate) async fn issue_dav_token(client: &Client, payload: serde_json::Value) -> IssuedDavToken {
    let resp = client.post("/users/me/dav-tokens", &payload).await;
    resp.check_created();
    resp.value()
        .as_object()
        .expect("issued dav token json object");
    serde_json::from_slice(&resp.body).expect("parse IssuedDavToken")
}

/// Sends an HTTP/WebDAV request authenticated with HTTP Basic (`user:token`).
pub(crate) async fn dav_send(
    base_url: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Vec<u8>,
) -> DavResp {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");
    let m = Method::from_bytes(method.as_bytes()).expect("valid method");
    let mut req = http.request(m, format!("{base_url}{path}")).body(body);
    if let Some(secret) = token {
        let cred = STANDARD.encode(format!("davuser:{secret}"));
        req = req.header("authorization", format!("Basic {cred}"));
    }
    for &(k, v) in extra_headers {
        req = req.header(k, v);
    }
    let resp = req.send().await.expect("send dav request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.bytes().await.expect("read dav body").to_vec();
    DavResp {
        status,
        headers,
        body: bytes,
    }
}
