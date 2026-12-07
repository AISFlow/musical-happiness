//! Paginated S3 `ListMultipartUploads` client for sweeping orphaned multipart uploads
//! under fvoci's configured key prefix.

use std::fmt;
use std::time::Duration;

use object_store::aws::{AwsAuthorizer, AwsCredential};
use object_store::client::{HttpRequest, HttpRequestBody};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::config::S3Config;
use crate::storage::StorageError;

/// One open S3 multipart upload reported by `ListMultipartUploads`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMultipartUpload {
    /// Storage path relative to fvoci's configured key prefix (for example `blobs/<uuid>`).
    pub path: String,
    /// S3 `UploadId` to pass to `AbortMultipartUpload`.
    pub upload_id: String,
    /// When S3 reports the upload was initiated (milliseconds since epoch), if parsed.
    pub initiated_at: Option<i64>,
}

/// Maximum UTF-8 byte length kept from an S3 error response body in diagnostics.
const MAX_ERROR_BODY_BYTES: usize = 200;

/// Minimal HTTP client for `GET /{bucket}?uploads` with optional AWS `SigV4` signing.
#[derive(Clone)]
pub(super) struct ListMultipartClient {
    http: reqwest::Client,
    base_url: String,
    region: String,
    access_key_id: String,
    secret_access_key: String,
    prefix: String,
}

impl fmt::Debug for ListMultipartClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListMultipartClient")
            .field("http", &self.http)
            .field("base_url", &self.base_url)
            .field("region", &self.region)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"<hidden>")
            .field("prefix", &self.prefix)
            .finish()
    }
}

impl ListMultipartClient {
    pub(super) fn new(config: &S3Config, prefix: String) -> Result<Self, StorageError> {
        let timeout = if config.timeout_ms > 0 {
            Duration::from_millis(u64::try_from(config.timeout_ms).unwrap_or(30_000))
        } else {
            Duration::from_secs(30)
        };
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(timeout)
            .build()
            .map_err(|error| StorageError::Config(format!("s3 list client: {error}")))?;
        let scheme = if config.https { "https" } else { "http" };
        let region = if config.region.is_empty() {
            "us-east-1".to_owned()
        } else {
            config.region.clone()
        };
        let base_url = if config.endpoint.is_empty() {
            format!("{scheme}://{}.s3.{region}.amazonaws.com", config.bucket)
        } else {
            let endpoint = config.endpoint.trim_end_matches('/');
            format!("{scheme}://{endpoint}/{}", config.bucket)
        };
        Ok(Self {
            http,
            base_url,
            region,
            access_key_id: config.access_key_id.clone(),
            secret_access_key: config.secret_access_key.clone(),
            prefix,
        })
    }

    /// Lists all open multipart uploads under `self.prefix`, following pagination markers.
    pub(super) async fn list_all(&self) -> Result<Vec<OpenMultipartUpload>, StorageError> {
        let mut results = Vec::new();
        let mut key_marker: Option<String> = None;
        let mut upload_id_marker: Option<String> = None;
        let strip_prefix = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix)
        };
        // Bound pagination pages as a defensive cap against buggy S3 servers.
        for _ in 0..1_000 {
            let url = self.page_url(key_marker.as_deref(), upload_id_marker.as_deref());
            let body = self.fetch_page(&url).await?;
            let page = parse_list_multipart_xml(&body, &strip_prefix)?;
            results.extend(page.uploads);
            if !page.is_truncated {
                break;
            }
            if page.next_key_marker.is_none() && page.next_upload_id_marker.is_none() {
                break;
            }
            key_marker = page.next_key_marker;
            upload_id_marker = page.next_upload_id_marker;
        }
        Ok(results)
    }

    fn page_url(&self, key_marker: Option<&str>, upload_id_marker: Option<&str>) -> String {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(marker) = key_marker {
            params.push(("key-marker", encode_query(marker)));
        }
        if !self.prefix.is_empty() {
            params.push(("prefix", encode_query(&format!("{}/", self.prefix))));
        }
        if let Some(marker) = upload_id_marker {
            params.push(("upload-id-marker", encode_query(marker)));
        }
        let mut url = format!("{}?uploads=", self.base_url);
        for (k, v) in params {
            url.push('&');
            url.push_str(k);
            url.push('=');
            url.push_str(&v);
        }
        url
    }

    async fn fetch_page(&self, url: &str) -> Result<String, StorageError> {
        let mut req = HttpRequest::new(HttpRequestBody::empty());
        *req.uri_mut() = url
            .parse()
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        if !self.access_key_id.is_empty() {
            let cred = AwsCredential {
                key_id: self.access_key_id.clone(),
                secret_key: self.secret_access_key.clone(),
                token: None,
            };
            let authorizer = AwsAuthorizer::new(&cred, "s3", &self.region);
            authorizer
                .try_authorize(&mut req, None)
                .map_err(StorageError::ObjectStore)?;
        }
        let mut builder = self.http.get(url);
        for (name, value) in req.headers() {
            builder = builder.header(name, value);
        }
        let resp = builder
            .send()
            .await
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        if !status.is_success() {
            return Err(StorageError::Io(std::io::Error::other(format!(
                "ListMultipartUploads returned HTTP {status}: {}",
                truncate_error_body(&text)
            ))));
        }
        Ok(text)
    }
}

fn truncate_error_body(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_ERROR_BODY_BYTES)]
}

fn encode_query(value: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

struct ParsedPage {
    uploads: Vec<OpenMultipartUpload>,
    is_truncated: bool,
    next_key_marker: Option<String>,
    next_upload_id_marker: Option<String>,
}

fn parse_list_multipart_xml(xml: &str, strip_prefix: &str) -> Result<ParsedPage, StorageError> {
    let mut reader = Reader::from_str(xml);
    let mut uploads = Vec::new();
    let mut is_truncated = false;
    let mut next_key_marker = None;
    let mut next_upload_id_marker = None;
    let mut in_upload = false;
    let mut cur_tag = String::new();
    let mut cur_key = String::new();
    let mut cur_id = String::new();
    let mut cur_init = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "Upload" {
                    in_upload = true;
                    cur_key.clear();
                    cur_id.clear();
                    cur_init.clear();
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) => {
                let text = e
                    .decode()
                    .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
                if in_upload {
                    match cur_tag.as_str() {
                        "Key" => cur_key.push_str(&text),
                        "UploadId" => cur_id.push_str(&text),
                        "Initiated" => cur_init.push_str(&text),
                        _ => {}
                    }
                } else {
                    match cur_tag.as_str() {
                        "IsTruncated" => is_truncated = text.trim() == "true",
                        "NextKeyMarker" if !text.is_empty() => {
                            next_key_marker = Some(text.into_owned());
                        }
                        "NextUploadIdMarker" if !text.is_empty() => {
                            next_upload_id_marker = Some(text.into_owned());
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "Upload" && in_upload {
                    in_upload = false;
                    if !cur_key.is_empty() && !cur_id.is_empty() {
                        let path = cur_key
                            .strip_prefix(strip_prefix)
                            .unwrap_or(&cur_key)
                            .to_owned();
                        let initiated_at = cur_init
                            .trim()
                            .parse::<jiff::Timestamp>()
                            .ok()
                            .map(jiff::Timestamp::as_millisecond);
                        uploads.push(OpenMultipartUpload {
                            path,
                            upload_id: std::mem::take(&mut cur_id),
                            initiated_at,
                        });
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(StorageError::Io(std::io::Error::other(error))),
            _ => {}
        }
    }
    Ok(ParsedPage {
        uploads,
        is_truncated,
        next_key_marker,
        next_upload_id_marker,
    })
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[test]
    fn truncate_error_body_respects_utf8_char_boundaries() {
        let mut body = "a".repeat(199);
        body.push_str("게이트웨이 오류");
        let truncated = truncate_error_body(&body);
        assert_eq!(truncated.len(), 199, "splits before multi-byte char at 200");
        assert!(truncated.bytes().all(|b| b == b'a'));

        let short = "게이트웨이";
        assert_eq!(truncate_error_body(short), short);

        let mut fits_first_char = "b".repeat(197);
        fits_first_char.push_str("게이트웨이 오류");
        let truncated_fit = truncate_error_body(&fits_first_char);
        assert_eq!(truncated_fit.len(), 200);
        assert!(truncated_fit.ends_with('게'));
    }

    #[tokio::test]
    async fn fetch_page_error_with_multibyte_body_at_byte_200_does_not_panic() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local listener");
        let addr = listener.local_addr().expect("local addr");
        let mut body = "x".repeat(199);
        body.push_str("게이트웨이 오류");
        let response = format!(
            "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 1024];
            let _ = stream.read(&mut buf).await;
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write response");
        });
        let config = S3Config {
            endpoint: addr.to_string(),
            bucket: "test-bucket".to_owned(),
            https: false,
            ..S3Config::default()
        };
        let client = ListMultipartClient::new(&config, String::new()).expect("client");
        let err = client
            .list_all()
            .await
            .expect_err("502 response must error cleanly without panicking");
        let msg = err.to_string();
        assert!(msg.contains("502"), "expected status in error: {msg}");
        assert!(msg.contains(&"x".repeat(199)), "expected prefix in error");
        server.await.expect("server task");
    }

    #[test]
    fn debug_redacts_secret_access_key() {
        let secret = "SUPER_SECRET_S3_KEY_VALUE";
        let config = S3Config {
            endpoint: "127.0.0.1:9000".to_owned(),
            bucket: "test-bucket".to_owned(),
            access_key_id: "AKIA_PUBLIC_ID".to_owned(),
            secret_access_key: secret.to_owned(),
            ..S3Config::default()
        };
        let client = ListMultipartClient::new(&config, "pfx".to_owned()).expect("client");
        let formatted = format!("{client:?}");
        assert!(
            formatted.contains("<hidden>"),
            "expected redacted placeholder: {formatted}"
        );
        assert!(
            !formatted.contains(secret),
            "secret_access_key leaked in Debug output: {formatted}"
        );
    }
}
