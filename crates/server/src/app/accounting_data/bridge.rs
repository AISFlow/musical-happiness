//! The client of the accounting data service the server's operator runs beside the
//! server (`FVOCI_ACCOUNTING_DATA_URL`): a generic, read-only HTTP bridge that knows no
//! dataset of it.
//!
//! The service's protocol, version 1, as this client speaks it: every request carries
//! `Authorization: Bearer <FVOCI_ACCOUNTING_DATA_TOKEN>` and nothing of who asks; every
//! answer but an export's is one JSON object.
//!
//! - `GET /v1/health`, `GET /v1/releases/current`, `GET /v1/dictionary`;
//! - `POST /v1/extract/preview` with `spec` or `specToml`, `limit` and `allowLicensed`;
//! - `POST /v1/lineage/resolve` with `table` and `obsId`, or `rawId`, `locator` and
//!   `resolver`, and `allowLicensed`;
//! - `POST /v1/extract/export` with `spec` or `specToml`, `format` and `allowLicensed`,
//!   answered by the file's bytes and the headers `x-accounting-release-id`,
//!   `x-accounting-license-class`, `x-accounting-spec-sha256` (64 hex digits) and
//!   `x-accounting-rows`.
//!
//! A refusal is `{"error": "<code>", "detail": "<text>"}`: of it the code alone, one of
//! the service's own words, is told to the asker.
//!
//! No redirect is followed, no proxy of the environment is used, every connection checks
//! resolved IPs against link-local/IMDS/unspecified/multicast/broadcast (and non-loopback
//! IPs for plaintext `http://`), concurrency is bounded globally, per-org and per-user,
//! and every call has a deadline that covers its whole answer.

use std::sync::Arc;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use fvoci_model::accounting_data::is_accounting_token;
use serde::Serialize;

use super::concurrency::{BridgeConcurrency, BridgeSlot};
use crate::config::accounting_data::{
    AccountingDataService, AccountingDataToken, BridgeResolver, BridgeScheme,
};
use crate::error::AppError;

/// The deadline of a health, release, dictionary or lineage call.
pub(crate) const SHORT_DEADLINE: Duration = Duration::from_secs(5);
/// The deadline of a preview.
pub(crate) const PREVIEW_DEADLINE: Duration = Duration::from_secs(15);
/// The deadline of an export, its bytes included.
pub(crate) const EXPORT_DEADLINE: Duration = Duration::from_secs(30);
/// The deadline of a connection.
const CONNECT_DEADLINE: Duration = Duration::from_secs(3);

/// The most bytes of a health or release answer.
pub(crate) const SMALL_ANSWER_BYTES: usize = 64 * 1024;
/// The most bytes of a dictionary or preview answer (4 MiB).
pub(crate) const LARGE_ANSWER_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes of a lineage answer (1 MiB).
pub(crate) const LINEAGE_ANSWER_BYTES: usize = 1024 * 1024;

/// The most bytes of a refusal's body that are read for its code.
const REFUSAL_BYTES: usize = 4 * 1024;

/// Why a call to the service failed; for the log, and for the asker the code of a
/// refusal alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BridgeFailure {
    /// No connection, or the deadline passed.
    Unreachable,
    /// The service refused the request as it was asked (a status of 400, 403, 404 or
    /// 422), with the code of its refusal if it gave one that is a word of the service.
    Refused(u16, Option<String>),
    /// The service said the extraction is over the export's bound (413).
    ExportTooLarge,
    /// The service answered with another status that is no success.
    Status(u16),
    /// The answer was over its bound.
    TooLarge,
    /// The answer was not what the protocol says.
    Malformed,
}

impl BridgeFailure {
    /// The failure's name in the log.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Refused(..) => "refused",
            Self::ExportTooLarge => "export_too_large",
            Self::Status(_) => "status",
            Self::TooLarge => "too_large",
            Self::Malformed => "malformed",
        }
    }
}

/// Zero-allocation deserialization target verifying that JSON bytes parse as a single
/// JSON object without building a `serde_json::Value` DOM on the heap.
struct JsonObjectOnly;

impl<'de> serde::Deserialize<'de> for JsonObjectOnly {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> serde::de::Visitor<'de> for MapVisitor {
            type Value = JsonObjectOnly;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(JsonObjectOnly)
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

/// One JSON object the service answered, as its bytes: checked to be one in O(1) extra
/// heap space, and passed on unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BridgeDocument(Bytes);

impl BridgeDocument {
    /// `bytes` if they are one JSON object (synchronously, O(1) heap overhead): UTF-8
    /// throughout, which the check of the object alone does not read in the strings it
    /// skips, as they are passed on as `application/json`.
    fn checked_sync(bytes: Bytes) -> Result<Self, BridgeFailure> {
        let text = std::str::from_utf8(&bytes).map_err(|_| BridgeFailure::Malformed)?;
        serde_json::from_str::<JsonObjectOnly>(text).map_err(|_| BridgeFailure::Malformed)?;
        Ok(Self(bytes))
    }

    /// Validates `bytes` as a JSON object, offloading large payloads (> 64 KiB) to a
    /// blocking worker so Tokio async executors are never stalled.
    async fn checked(bytes: Bytes) -> Result<Self, BridgeFailure> {
        if bytes.len() <= SMALL_ANSWER_BYTES {
            return Self::checked_sync(bytes);
        }
        tokio::task::spawn_blocking(move || Self::checked_sync(bytes))
            .await
            .map_err(|_| BridgeFailure::Unreachable)?
    }

    /// The object's bytes.
    pub(crate) fn into_bytes(self) -> Bytes {
        self.0
    }
}

/// An export as the service began to answer it: what it says of the file, and the
/// answer whose body is the file.
#[derive(Debug)]
pub(crate) struct BridgeExport {
    /// The answer, its body still to be read ([`reqwest::Response::chunk`]).
    pub(crate) response: reqwest::Response,
    /// The length the answer declared, if it did.
    pub(crate) declared_len: Option<u64>,
    /// The release extracted from.
    pub(crate) release_id: String,
    /// The licence class of the data.
    pub(crate) license_class: String,
    /// The SHA-256 of the canonical specification, in lower-case hex.
    pub(crate) spec_sha256: String,
    /// The rows extracted, if the service said.
    pub(crate) rows: Option<u64>,
}

/// The client of the operator's accounting data service.
#[derive(Debug)]
pub(crate) struct AccountingBridge {
    client: reqwest::Client,
    origin: String,
    token: AccountingDataToken,
    concurrency: BridgeConcurrency,
}

impl AccountingBridge {
    /// A client of `service` that follows no redirect, uses no proxy of the environment,
    /// validates every resolved IP on connection, and bounds outbound concurrency.
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS stack cannot be set up.
    pub(crate) fn new(service: AccountingDataService) -> anyhow::Result<Self> {
        let scheme = BridgeScheme::of_origin(&service.origin);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .https_only(scheme == BridgeScheme::Https)
            .dns_resolver(Arc::new(BridgeResolver::new(scheme)))
            .connect_timeout(CONNECT_DEADLINE)
            .build()?;
        Ok(Self {
            client,
            origin: service.origin,
            token: service.token,
            concurrency: BridgeConcurrency::new(),
        })
    }

    /// Acquires a bounded concurrency slot (global + per-org + per-user), or returns `429`.
    pub(super) fn try_acquire(&self, org_id: &str, user_id: &str) -> Result<BridgeSlot, AppError> {
        self.concurrency.try_acquire(org_id, user_id)
    }

    /// `GET path`, answered by one JSON object of at most `bound` bytes.
    pub(crate) async fn read(
        &self,
        path: &str,
        deadline: Duration,
        bound: usize,
    ) -> Result<BridgeDocument, BridgeFailure> {
        let request = self.client.get(self.address(path));
        self.document(request, deadline, bound).await
    }

    /// `POST path` with `body` as JSON, answered by one JSON object of at most `bound`
    /// bytes.
    pub(crate) async fn ask<B: Serialize + Sync>(
        &self,
        path: &str,
        body: &B,
        deadline: Duration,
        bound: usize,
    ) -> Result<BridgeDocument, BridgeFailure> {
        let request = self.client.post(self.address(path)).json(body);
        self.document(request, deadline, bound).await
    }

    /// `POST /v1/extract/export` with `body` as JSON: the answer once its status and
    /// headers are in, its body still to be read within [`EXPORT_DEADLINE`].
    pub(crate) async fn export<B: Serialize + Sync>(
        &self,
        body: &B,
    ) -> Result<BridgeExport, BridgeFailure> {
        let request = self
            .client
            .post(self.address("/v1/extract/export"))
            .header("accept", "*/*")
            .json(body);
        let response = self.send(request, EXPORT_DEADLINE).await?;
        let header = |name: &str| -> Result<String, BridgeFailure> {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .filter(|value| is_accounting_token(value))
                .map(str::to_owned)
                .ok_or(BridgeFailure::Malformed)
        };
        let release_id = header("x-accounting-release-id")?;
        let license_class = header("x-accounting-license-class")?;
        let spec_sha256 = header("x-accounting-spec-sha256")?;
        let is_sha256 = spec_sha256.len() == 64
            && spec_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !is_sha256 {
            return Err(BridgeFailure::Malformed);
        }
        let rows = match response.headers().get("x-accounting-rows") {
            None => None,
            Some(value) => Some(
                value
                    .to_str()
                    .ok()
                    .and_then(|text| text.parse::<u64>().ok())
                    .ok_or(BridgeFailure::Malformed)?,
            ),
        };
        Ok(BridgeExport {
            declared_len: response.content_length(),
            response,
            release_id,
            license_class,
            spec_sha256,
            rows,
        })
    }

    fn address(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// Sends `request` with the token and `deadline`, and checks the status.
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        deadline: Duration,
    ) -> Result<reqwest::Response, BridgeFailure> {
        let response = request
            .bearer_auth(self.token.expose())
            .timeout(deadline)
            .send()
            .await
            .map_err(|_| BridgeFailure::Unreachable)?;
        let status = response.status().as_u16();
        match status {
            200..=299 => Ok(response),
            400 | 403 | 404 | 422 => {
                Err(BridgeFailure::Refused(status, refusal_code(response).await))
            }
            413 => Err(BridgeFailure::ExportTooLarge),
            _ => Err(BridgeFailure::Status(status)),
        }
    }

    async fn document(
        &self,
        request: reqwest::RequestBuilder,
        deadline: Duration,
        bound: usize,
    ) -> Result<BridgeDocument, BridgeFailure> {
        let mut response = self
            .send(request.header("accept", "application/json"), deadline)
            .await?;
        let declared = response.content_length().map(usize::try_from);
        if declared.is_some_and(|len| len.map_or(true, |len| len > bound)) {
            return Err(BridgeFailure::TooLarge);
        }
        let mut read = BytesMut::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| BridgeFailure::Unreachable)?
        {
            if read.len().saturating_add(chunk.len()) > bound {
                return Err(BridgeFailure::TooLarge);
            }
            read.extend_from_slice(&chunk);
        }
        BridgeDocument::checked(read.freeze()).await
    }
}

/// The code of a refusal (`{"error": "<code>"}`), if its body says one that is a word of
/// the service: 1-64 lower-case ASCII letters, digits and `_`. Nothing else of the body
/// is kept. Stream I/O errors return `None` rather than parsing a truncated buffer.
async fn refusal_code(mut response: reqwest::Response) -> Option<String> {
    let mut read = BytesMut::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if read.len().saturating_add(chunk.len()) > REFUSAL_BYTES {
                    return None;
                }
                read.extend_from_slice(&chunk);
            }
            Ok(None) => return code_of(&read),
            Err(error) => {
                tracing::debug!(%error, "reading accounting refusal body failed");
                return None;
            }
        }
    }
}

fn code_of(body: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Refusal {
        error: String,
    }
    let refusal: Refusal = serde_json::from_slice(body).ok()?;
    let word = !refusal.error.is_empty()
        && refusal.error.len() <= 64
        && refusal
            .error
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    word.then_some(refusal.error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_tells_its_code_and_nothing_else() {
        let code = |body: &str| code_of(body.as_bytes());
        assert_eq!(
            code(r#"{"error":"licensed_data","detail":"x"}"#).as_deref(),
            Some("licensed_data")
        );
        for body in [
            r#"{"error":"Path /srv/x"}"#,
            r#"{"detail":"no code"}"#,
            "not json",
            r#"{"error":""}"#,
        ] {
            assert_eq!(code(body), None, "{body}");
        }
    }

    #[tokio::test]
    async fn a_document_is_one_json_object_checked_without_dom() {
        assert!(
            BridgeDocument::checked(Bytes::from_static(b"{\"a\":[1,2]}"))
                .await
                .is_ok()
        );
        // Exercise the spawn_blocking path (> SMALL_ANSWER_BYTES).
        let large = format!("{{\"v\":\"{}\"}}", "x".repeat(SMALL_ANSWER_BYTES + 16));
        assert!(BridgeDocument::checked(Bytes::from(large)).await.is_ok());
        let not_utf8 = b"{\"v\":\"\xff\"}";
        for bytes in [
            &b"[1]"[..],
            b"\"text\"",
            b"{",
            b"",
            b"null",
            b"{}{}",
            not_utf8,
        ] {
            assert_eq!(
                BridgeDocument::checked(Bytes::copy_from_slice(bytes)).await,
                Err(BridgeFailure::Malformed),
                "{bytes:?}"
            );
        }
    }
}
