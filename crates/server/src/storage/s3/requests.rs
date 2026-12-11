//! The requests to the bucket that `object_store` does not make as the server needs them:
//! the listing of the uploads in parts under fvoci's key prefix (`ListMultipartUploads`,
//! for the sweep of the orphaned ones), and the completion of an upload in parts that
//! refuses to replace an object (`CompleteMultipartUpload` with `If-None-Match: *`, which
//! `MultipartStore::complete_multipart` does not send).

use std::fmt::{self, Write as _};
use std::time::Duration;

use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey, AwsAuthorizer, AwsCredentialProvider};
use object_store::client::{HttpRequest, HttpRequestBody};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use quick_xml::Reader;
use quick_xml::escape::escape;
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
    list_timeout: Duration,
    completion_timeout: Duration,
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
            .field("list_timeout", &self.list_timeout)
            .field("completion_timeout", &self.completion_timeout)
            .finish()
    }
}

/// Where the store's requests go and the region they are signed for, as the builder of
/// `object_store` resolved them from the configuration and the environment, so that
/// every request reaches the bucket the store's own do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reach {
    pub(super) region: String,
    pub(super) base_url: String,
}

impl Reach {
    /// The reach of the store `builder` builds, as `AmazonS3Builder::build` makes its
    /// bucket endpoint (an S3 endpoint before a generic one, by path unless told).
    pub(super) fn of(builder: &AmazonS3Builder) -> Self {
        let value =
            |key: AmazonS3ConfigKey| builder.get_config_value(&key).filter(|v| !v.is_empty());
        let region = value(AmazonS3ConfigKey::Region).unwrap_or_else(|| "us-east-1".to_owned());
        let bucket = value(AmazonS3ConfigKey::Bucket).unwrap_or_default();
        let by_host =
            value(AmazonS3ConfigKey::VirtualHostedStyleRequest).is_some_and(|v| v == "true");
        let endpoint =
            value(AmazonS3ConfigKey::S3Endpoint).or_else(|| value(AmazonS3ConfigKey::Endpoint));
        let base_url = match (endpoint, by_host) {
            (Some(endpoint), true) => endpoint.trim_end_matches('/').to_owned(),
            (Some(endpoint), false) => format!("{}/{bucket}", endpoint.trim_end_matches('/')),
            (None, true) => format!("https://{bucket}.s3.{region}.amazonaws.com"),
            (None, false) => format!("https://s3.{region}.amazonaws.com/{bucket}"),
        };
        Self { region, base_url }
    }
}

impl BucketRequests {
    /// Requests to the bucket at `reach`. A list is given 30 seconds, a completion an
    /// hour, as the store's own requests (a store that completes slowly answers late);
    /// either waits 30 seconds at most for the next bytes of an answer. A positive
    /// `timeout_ms` bounds each of them instead.
    pub(super) fn new(
        config: &S3Config,
        reach: Reach,
        prefix: String,
        credentials: Option<AwsCredentialProvider>,
    ) -> Result<Self, StorageError> {
        let mut http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5));
        let (list_timeout, completion_timeout) =
            if let Ok(millis @ 1..) = u64::try_from(config.timeout_ms) {
                (Duration::from_millis(millis), Duration::from_millis(millis))
            } else {
                http = http.read_timeout(Duration::from_secs(30));
                (Duration::from_secs(30), Duration::from_hours(1))
            };
        let http = http
            .build()
            .map_err(|error| StorageError::Config(format!("s3 list client: {error}")))?;
        Ok(Self {
            http,
            base_url: reach.base_url,
            region: reach.region,
            credentials,
            prefix,
            list_timeout,
            completion_timeout,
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
            let _ = write!(
                body,
                "<Part><PartNumber>{number}</PartNumber><ETag>{etag}</ETag></Part>"
            );
        }
        body.push_str("</CompleteMultipartUpload>");
        let headers = [("if-none-match", "*"), ("content-type", "application/xml")];
        let (status, text) = self
            .send(
                Verb::Post,
                &url,
                &headers,
                body.into_bytes(),
                self.completion_timeout,
            )
            .await?;
        match status {
            412 => Err(StorageError::AlreadyExists(path.to_owned())),
            404 => Err(StorageError::NotFound(path.to_owned())),
            400 => Err(StorageError::InvalidPart(format!(
                "CompleteMultipartUpload refused the parts: {}",
                bucket_said(&text)
            ))),
            // A completion that fails late is answered 200 with an error as the body.
            200..=299 if is_completion(&text) => Ok(()),
            status => Err(StorageError::Io(std::io::Error::other(format!(
                "CompleteMultipartUpload returned HTTP {status}: {}",
                bucket_said(&text)
            )))),
        }
    }

    /// Sends one request of `method` to `url` with `headers` and `body`, signed, and
    /// returns the status and the text of the answer.
    async fn send(
        &self,
        verb: Verb,
        url: &str,
        headers: &[(&'static str, &str)],
        body: Vec<u8>,
        total: Duration,
    ) -> Result<(u16, String), StorageError> {
        let mut req = HttpRequest::new(HttpRequestBody::from(body.clone()));
        *req.uri_mut() = url
            .parse()
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        *req.method_mut() = verb
            .name()
            .parse()
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        for &(name, value) in headers {
            let value = value
                .parse()
                .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
            req.headers_mut().insert(name, value);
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
        let builder = match verb {
            Verb::Get => self.http.get(url),
            Verb::Post => self.http.post(url),
        };
        let mut builder = builder.timeout(total).body(body);
        for (name, value) in req.headers() {
            builder = builder.header(name, value);
        }
        let resp = builder
            .send()
            .await
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .await
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))?;
        Ok((status, text))
    }

    async fn fetch_page(&self, url: &str) -> Result<String, StorageError> {
        let (status, text) = self
            .send(Verb::Get, url, &[], Vec::new(), self.list_timeout)
            .await?;
        if !(200..300).contains(&status) {
            return Err(StorageError::Io(std::io::Error::other(format!(
                "ListMultipartUploads returned HTTP {status}: {}",
                bucket_said(&text)
            ))));
        }
        Ok(text)
    }
}

/// The methods of the requests made here.
#[derive(Debug, Clone, Copy)]
enum Verb {
    Get,
    Post,
}

impl Verb {
    const fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

/// What the bucket said in `text`, for an error: the `Code` and `Message` of an S3
/// error document and nothing more of it (the document of a refused signature names
/// the key and what was signed), or the start of a body that is no such document.
fn bucket_said(text: &str) -> String {
    let element = |name: &str| {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        let start = text.find(&open)? + open.len();
        let end = text.get(start..)?.find(&close)? + start;
        text.get(start..end)
    };
    match (element("Code"), element("Message")) {
        (Some(code), Some(message)) => format!("{code}: {}", truncate_error_body(message)),
        (Some(code), None) => truncate_error_body(code).to_owned(),
        (None, _) => truncate_error_body(text).to_owned(),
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
mod tests;
