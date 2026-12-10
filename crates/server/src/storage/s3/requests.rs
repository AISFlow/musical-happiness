//! The requests to the bucket that `object_store` does not make as the server needs them:
//! the listing of the uploads in parts under fvoci's key prefix (`ListMultipartUploads`,
//! for the sweep of the orphaned ones), and the completion of an upload in parts that
//! refuses to replace an object (`CompleteMultipartUpload` with `If-None-Match: *`, which
//! `MultipartStore::complete_multipart` does not send).

use std::fmt;
use std::time::Duration;

use object_store::aws::{AwsAuthorizer, AwsCredentialProvider};
use object_store::client::{HttpRequest, HttpRequestBody};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use quick_xml::Reader;
use quick_xml::escape::escape;
use quick_xml::events::Event;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, HeaderName, IF_NONE_MATCH};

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

/// The characters of a key written into the path of a URL as they are: those AWS's
/// URI encoding leaves, and the slash between the segments (as `object_store` writes it).
pub(super) const KEY_IN_PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'/');

/// Minimal HTTP client for the bucket's own requests, signed with AWS `SigV4` by the
/// credentials `object_store` reads (the configuration's key, or the environment's).
#[derive(Clone)]
pub(super) struct BucketRequests {
    http: reqwest::Client,
    base_url: String,
    region: String,
    /// `None` sends the requests unsigned, as to a store that asks for no signature.
    credentials: Option<AwsCredentialProvider>,
    prefix: String,
}

impl fmt::Debug for BucketRequests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BucketRequests")
            .field("http", &self.http)
            .field("base_url", &self.base_url)
            .field("region", &self.region)
            .field(
                "credentials",
                &self.credentials.as_ref().map(|_| "<hidden>"),
            )
            .field("prefix", &self.prefix)
            .finish()
    }
}

impl BucketRequests {
    pub(super) fn new(
        config: &S3Config,
        prefix: String,
        credentials: Option<AwsCredentialProvider>,
    ) -> Result<Self, StorageError> {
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
            credentials,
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

    /// Completes the upload in parts `upload_id` of the object `key` (as `object_store`
    /// writes it, with the prefix) from `parts`, the entity tags of parts 1, 2, … in
    /// order, only if no object is stored at `key`: the condition is the store's own,
    /// checked against what the bucket holds as the upload completes.
    ///
    /// # Errors
    ///
    /// [`StorageError::AlreadyExists`] if an object is there (`412`),
    /// [`StorageError::NotFound`] if the upload is gone (`404`), [`StorageError::InvalidPart`]
    /// if the store refuses the parts (`400`), and an I/O error for any other answer.
    pub(super) async fn complete_new(
        &self,
        key: &str,
        path: &str,
        upload_id: &str,
        parts: &[String],
    ) -> Result<(), StorageError> {
        let url = format!(
            "{}/{}?uploadId={}",
            self.base_url,
            utf8_percent_encode(key, KEY_IN_PATH),
            encode_query(upload_id)
        );
        let mut body = String::from("<CompleteMultipartUpload>");
        for (index, etag) in parts.iter().enumerate() {
            let number = index + 1;
            let etag = escape(etag);
            body.push_str(&format!(
                "<Part><PartNumber>{number}</PartNumber><ETag>{etag}</ETag></Part>"
            ));
        }
        body.push_str("</CompleteMultipartUpload>");
        let headers = [(IF_NONE_MATCH, "*"), (CONTENT_TYPE, "application/xml")];
        let (status, text) = self
            .send(reqwest::Method::POST, &url, &headers, body.into_bytes())
            .await?;
        match status {
            StatusCode::PRECONDITION_FAILED => Err(StorageError::AlreadyExists(path.to_owned())),
            StatusCode::NOT_FOUND => Err(StorageError::NotFound(path.to_owned())),
            StatusCode::BAD_REQUEST => Err(StorageError::InvalidPart(format!(
                "CompleteMultipartUpload refused the parts: {}",
                truncate_error_body(&text)
            ))),
            // A completion that fails late is answered 200 with an error as the body.
            status if status.is_success() && is_completion(&text) => Ok(()),
            status => Err(StorageError::Io(std::io::Error::other(format!(
                "CompleteMultipartUpload returned HTTP {status}: {}",
                truncate_error_body(&text)
            )))),
        }
    }

    /// Sends one request of `method` to `url` with `headers` and `body`, signed, and
    /// returns the status and the text of the answer.
    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: &[(HeaderName, &str)],
        body: Vec<u8>,
    ) -> Result<(StatusCode, String), StorageError> {
        let mut req = HttpRequest::new(HttpRequestBody::from(body.clone()));
        *req.uri_mut() = url
            .parse()
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        *req.method_mut() = method.clone();
        for (name, value) in headers {
            let value = value
                .parse()
                .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
            req.headers_mut().insert(name.clone(), value);
        }
        if let Some(credentials) = &self.credentials {
            let cred = credentials
                .get_credential()
                .await
                .map_err(StorageError::ObjectStore)?;
            let authorizer = AwsAuthorizer::new(&cred, "s3", &self.region);
            authorizer
                .try_authorize(&mut req, None)
                .map_err(StorageError::ObjectStore)?;
        }
        let mut builder = self.http.request(method, url).body(body);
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
        Ok((status, text))
    }

    async fn fetch_page(&self, url: &str) -> Result<String, StorageError> {
        let (status, text) = self
            .send(reqwest::Method::GET, url, &[], Vec::new())
            .await?;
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
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

/// Whether the XML document `xml` says an upload in parts completed: its first element
/// is `CompleteMultipartUploadResult`. An error, or what is no such document, is not.
fn is_completion(xml: &str) -> bool {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element)) => {
                return element.local_name().as_ref() == b"CompleteMultipartUploadResult";
            }
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => {}
        }
    }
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
        let client = BucketRequests::new(&config, String::new(), None).expect("client");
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
        let credentials: AwsCredentialProvider = std::sync::Arc::new(
            object_store::StaticCredentialProvider::new(object_store::aws::AwsCredential {
                key_id: config.access_key_id.clone(),
                secret_key: secret.to_owned(),
                token: None,
            }),
        );
        let client =
            BucketRequests::new(&config, "pfx".to_owned(), Some(credentials)).expect("client");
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
