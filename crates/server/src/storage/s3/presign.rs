//! The requests the server signs for a browser to make of the bucket itself, at the
//! bucket's public URL (`file_storage_s3.public_url`): the `PUT` of a new object, which
//! the store refuses where one is (`If-None-Match: *`), and the `PUT` of one part of an
//! upload in parts the server opened. Each names its exact length, so that a body of
//! another length is refused, and is good for [`SIGNED_REQUEST_LIFETIME`] at most. They
//! are signed with the key the server reads the bucket with, which stays on the server.

use std::fmt;
use std::time::{Duration, SystemTime};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::requests::KEY_IN_PATH;
use super::{S3Files, StorageError};
use crate::auth::sigv4::{Signed, Signer, presign_s3};

/// The characters a query value keeps as they are: RFC 3986's unreserved.
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// How long after it is signed a request may be made: five minutes.
pub const SIGNED_REQUEST_LIFETIME: Duration = Duration::from_mins(5);

/// A request a browser makes of the bucket as the server signed it. Its URL is a
/// secret while it lasts: shown (`Debug`), it carries no signature or key.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedRequest {
    /// The URL, its signature in its query.
    pub url: String,
    /// The headers to send with exactly these values, besides `Content-Length`, which
    /// the browser writes from the body it is given.
    pub headers: Vec<(String, String)>,
}

impl fmt::Debug for SignedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedRequest")
            .field("url", &without_signature(&self.url))
            .field("headers", &self.headers)
            .finish()
    }
}

/// `url` with the values of its signature and of the key it names taken out.
#[must_use]
pub(super) fn without_signature(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    let query: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _))
                if [
                    "x-amz-signature",
                    "x-amz-credential",
                    "x-amz-security-token",
                ]
                .contains(&name.to_ascii_lowercase().as_str()) =>
            {
                format!("{name}=<redacted>")
            }
            _ => pair.to_owned(),
        })
        .collect();
    format!("{base}?{}", query.join("&"))
}

/// The header that asks the store to encrypt an object with keys it manages, and its value.
const SSE_HEADER: &str = "x-amz-server-side-encryption";
const SSE_S3: &str = "AES256";

impl S3Files {
    /// Whether a browser may send objects to the bucket itself: it has a public URL.
    pub fn signs_uploads(&self) -> bool {
        self.public.is_some()
    }

    /// The origin a browser sends objects to (`https://host[:port]`), when it may.
    pub fn upload_origin(&self) -> Option<String> {
        self.public.as_ref().map(|public| public.origin.clone())
    }

    /// The `PUT` of a new object of `length` bytes of `content_type` at `path`, signed
    /// at `at`: the store takes it once, and only with that length and type.
    ///
    /// # Errors
    ///
    /// [`StorageError::Config`] with no public URL, [`StorageError::InvalidPath`], and
    /// the errors of reading the key.
    pub async fn sign_new_object(
        &self,
        path: &str,
        length: u64,
        content_type: &str,
        at: SystemTime,
    ) -> Result<SignedRequest, StorageError> {
        let length = length.to_string();
        let mut sent = vec![("content-type", content_type), ("if-none-match", "*")];
        let mut headers = vec![
            ("Content-Type".to_owned(), content_type.to_owned()),
            ("If-None-Match".to_owned(), "*".to_owned()),
        ];
        // As the store's own writes ask (`server_side_encryption`); R2 takes no such
        // header, and encrypts every object itself.
        if self.encrypts {
            sent.push((SSE_HEADER, SSE_S3));
            headers.push(("x-amz-server-side-encryption".to_owned(), SSE_S3.to_owned()));
        }
        let url = self.sign(path, &[], &length, &sent, at).await?;
        Ok(SignedRequest { url, headers })
    }

    /// The `PUT` of part `part_number` (from 1) of `length` bytes of the upload in parts
    /// `upload_id` to `path`, signed at `at`.
    ///
    /// # Errors
    ///
    /// As [`S3Files::sign_new_object`].
    pub async fn sign_part(
        &self,
        path: &str,
        upload_id: &str,
        part_number: usize,
        length: u64,
        at: SystemTime,
    ) -> Result<SignedRequest, StorageError> {
        let number = part_number.to_string();
        let query = [("partNumber", number.as_str()), ("uploadId", upload_id)];
        let url = self
            .sign(path, &query, &length.to_string(), &[], at)
            .await?;
        Ok(SignedRequest {
            url,
            headers: Vec::new(),
        })
    }

    /// The URL of a `PUT` to `path` with `query`, signed at `at` for its host, `length`
    /// and the headers `sent`.
    async fn sign(
        &self,
        path: &str,
        query: &[(&str, &str)],
        length: &str,
        sent: &[(&str, &str)],
        at: SystemTime,
    ) -> Result<String, StorageError> {
        let Some(public) = &self.public else {
            return Err(StorageError::Config(
                "file_storage_s3.public_url is empty".to_owned(),
            ));
        };
        let key = self.key(path)?;
        let mut url = format!(
            "{}/{}",
            public.base,
            utf8_percent_encode(key.as_ref(), KEY_IN_PATH)
        );
        let mut separator = '?';
        for (name, value) in query {
            url.push(separator);
            separator = '&';
            url.push_str(name);
            url.push('=');
            url.extend(utf8_percent_encode(value, UNRESERVED));
        }
        let mut headers = vec![("host", public.host.as_str()), ("content-length", length)];
        headers.extend_from_slice(sent);
        let credential = self
            .multipart
            .credentials()
            .get_credential()
            .await
            .map_err(StorageError::ObjectStore)?;
        let key = Signer {
            access_key_id: &credential.key_id,
            secret_access_key: &credential.secret_key,
            session_token: credential.token.as_deref(),
            region: &self.region,
            service: "s3",
        };
        let signed = Signed {
            method: "PUT",
            url: &url,
            headers: &headers,
        };
        presign_s3(&key, &signed, SIGNED_REQUEST_LIFETIME, at)
            .map_err(|error| StorageError::Io(std::io::Error::other(error)))
    }
}
