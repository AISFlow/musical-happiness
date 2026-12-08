//! The accounting data module of a workspace (`/api/v1/w/{workspaceId}/accounting-data`):
//! on only for an organization the server's operator turned it on for
//! (`organizations.secret_accounting_enabled`), and a read-only bridge to the operator's
//! accounting data service ([`AccountingBridge`]).
//!
//! What goes to the service is the extraction a request describes and nothing else: no
//! identifier of the user, the workspace or the organization, and nothing of what is
//! written in boards, wikis, personal spaces or diaries. What comes back is passed on as
//! the service answered it, or, for an export, stored with a board of the workspace.

mod bridge;

use bytes::Bytes;
use fvoci_model::CleanFilename;
use fvoci_model::accounting_data::{
    ACCOUNTING_EXPORT_MAX_BYTES, AccountingExportFormat, AccountingExportRequest,
    AccountingExtraction, AccountingLineageRequest, AccountingPreviewRequest,
};
use serde::Serialize;

pub(crate) use self::bridge::AccountingBridge;
use self::bridge::{
    BridgeDocument, BridgeFailure, LARGE_ANSWER_BYTES, LINEAGE_ANSWER_BYTES, PREVIEW_DEADLINE,
    SHORT_DEADLINE, SMALL_ANSWER_BYTES,
};
use super::App;
use super::blob_sink::{BlobCapture, StreamingBlobSink};
use crate::error::{AppError, Reason};
use crate::metrics::UploadAbortReason;

/// What a preview sends the service.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewAsk<'a> {
    #[serde(flatten)]
    extraction: &'a AccountingExtraction,
    limit: u32,
    allow_licensed: bool,
}

/// What an export sends the service.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportAsk<'a> {
    #[serde(flatten)]
    extraction: &'a AccountingExtraction,
    format: AccountingExportFormat,
    allow_licensed: bool,
}

/// An extraction stored as a file of a board, and what the service said of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredExtraction {
    /// The file's identifier.
    pub(crate) file_id: String,
    /// The file's size in bytes.
    pub(crate) size: u64,
    /// The release extracted from.
    pub(crate) release_id: String,
    /// The licence class of the data.
    pub(crate) license_class: String,
    /// The SHA-256 of the canonical specification, in hex.
    pub(crate) spec_sha256: String,
    /// The rows extracted, if the service said.
    pub(crate) rows: Option<u64>,
}

impl App {
    /// Whether the accounting data module is on for the organization this handle is
    /// behind.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn accounting_enabled(&self) -> Result<bool, AppError> {
        Ok(self.store().secret_accounting_enabled().await?)
    }

    /// Whether the service is configured and, if it is, its health and current release,
    /// as one JSON object (`AccountingDataStatus`); no release where the service has
    /// none built (its 404 `no_release`).
    ///
    /// # Errors
    ///
    /// Returns 503 (`accounting_bridge_unavailable`) if the configured service fails.
    pub(crate) async fn accounting_status(&self) -> Result<Bytes, AppError> {
        let Some(bridge) = self.inner.accounting.as_ref() else {
            return Ok(Bytes::from_static(b"{\"configured\":false}"));
        };
        let health = bridge.read("/v1/health", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let release = bridge.read("/v1/releases/current", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let (health, release) = tokio::join!(health, release);
        let health = health.map_err(bridge_error)?.into_bytes();
        let release = match release {
            Ok(release) => Some(release.into_bytes()),
            Err(BridgeFailure::Refused(404, _)) => None,
            Err(failure) => return Err(bridge_error(failure)),
        };
        // JSON objects the bridge checked, put into a third as they are.
        let mut status =
            Vec::with_capacity(health.len() + release.as_ref().map_or(0, Bytes::len) + 48);
        status.extend_from_slice(b"{\"configured\":true,\"health\":");
        status.extend_from_slice(&health);
        if let Some(release) = release {
            status.extend_from_slice(b",\"release\":");
            status.extend_from_slice(&release);
        }
        status.push(b'}');
        Ok(Bytes::from(status))
    }

    /// The service's variable dictionary, as it answered it.
    ///
    /// # Errors
    ///
    /// Returns 503 (`accounting_bridge_unavailable`) if the service is not configured or
    /// fails.
    pub(crate) async fn accounting_dictionary(&self) -> Result<Bytes, AppError> {
        let document = self
            .accounting_bridge()?
            .read("/v1/dictionary", SHORT_DEADLINE, LARGE_ANSWER_BYTES)
            .await;
        Ok(document.map_err(bridge_error)?.into_bytes())
    }

    /// A preview of `request`'s extraction, as the service answered it.
    ///
    /// # Errors
    ///
    /// Returns 400 (`accounting_request_refused`) if the service refused the extraction,
    /// and 503 (`accounting_bridge_unavailable`) as [`App::accounting_dictionary`].
    pub(crate) async fn accounting_preview(
        &self,
        request: &AccountingPreviewRequest,
    ) -> Result<Bytes, AppError> {
        let ask = PreviewAsk {
            extraction: &request.extraction,
            limit: request.limit,
            allow_licensed: request.allow_licensed,
        };
        let document = self
            .accounting_bridge()?
            .ask(
                "/v1/extract/preview",
                &ask,
                PREVIEW_DEADLINE,
                LARGE_ANSWER_BYTES,
            )
            .await;
        Ok(document.map_err(bridge_error)?.into_bytes())
    }

    /// Where a value came from, as the service answered it.
    ///
    /// # Errors
    ///
    /// As [`App::accounting_preview`].
    pub(crate) async fn accounting_lineage(
        &self,
        request: &AccountingLineageRequest,
    ) -> Result<Bytes, AppError> {
        let document: Result<BridgeDocument, BridgeFailure> = self
            .accounting_bridge()?
            .ask(
                "/v1/lineage/resolve",
                request,
                SHORT_DEADLINE,
                LINEAGE_ANSWER_BYTES,
            )
            .await;
        Ok(document.map_err(bridge_error)?.into_bytes())
    }

    /// Streams `request`'s extraction from the service into a new file of the board
    /// `container_id`, named `name`, without holding more than one part of it: refused
    /// unread if the service declares more than 50 MiB, and cut off at the first byte
    /// over. A refused or failed export leaves no file and no reservation.
    ///
    /// The caller has checked that `user_id` may add files to the board.
    ///
    /// # Errors
    ///
    /// Returns 413 past 50 MiB, the errors of [`StreamingBlobSink`] (the file's limit,
    /// 507 `storage_full`), and those of [`App::accounting_preview`].
    pub(crate) async fn accounting_export(
        &self,
        user_id: &str,
        request: &AccountingExportRequest,
        name: &CleanFilename,
    ) -> Result<StoredExtraction, AppError> {
        let ask = ExportAsk {
            extraction: &request.extraction,
            format: request.format,
            allow_licensed: request.allow_licensed,
        };
        let mut export = self
            .accounting_bridge()?
            .export(&ask)
            .await
            .map_err(bridge_error)?;
        if export
            .declared_len
            .is_some_and(|len| len > ACCOUNTING_EXPORT_MAX_BYTES)
        {
            return Err(AppError::payload_too_large(ACCOUNTING_EXPORT_MAX_BYTES));
        }
        let mut sink =
            StreamingBlobSink::begin(self.clone(), export.declared_len, BlobCapture::Disabled)
                .await?;
        let mut size: u64 = 0;
        loop {
            let chunk = match export.response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    sink.abort_with_reason(UploadAbortReason::Error).await;
                    return Err(bridge_error(BridgeFailure::Unreachable));
                }
            };
            size = size.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if size > ACCOUNTING_EXPORT_MAX_BYTES {
                sink.abort_with_reason(UploadAbortReason::PayloadTooLarge)
                    .await;
                return Err(AppError::payload_too_large(ACCOUNTING_EXPORT_MAX_BYTES));
            }
            // A refused write has aborted the sink already.
            sink.write(&chunk).await?;
        }
        let file_id = sink
            .finish_file(&request.container_id, name, user_id)
            .await?;
        Ok(StoredExtraction {
            file_id,
            size,
            release_id: export.release_id,
            license_class: export.license_class,
            spec_sha256: export.spec_sha256,
            rows: export.rows,
        })
    }

    fn accounting_bridge(&self) -> Result<&AccountingBridge, AppError> {
        self.inner.accounting.as_ref().ok_or_else(|| {
            AppError::service_unavailable("the accounting data service is not configured")
                .with_reason(Reason::AccountingBridgeUnavailable)
        })
    }
}

/// The error the asker gets of a failed call: nothing of the service's answer, its
/// address or its token, which only the log names by kind.
fn bridge_error(failure: BridgeFailure) -> AppError {
    tracing::warn!(
        failure = failure.kind(),
        "a call to the accounting data service failed"
    );
    match failure {
        BridgeFailure::Refused(_, code) => {
            let said = code.map_or_else(String::new, |code| format!(" ({code})"));
            AppError::bad_request(format!(
                "the accounting data service refused the extraction{said}"
            ))
            .with_reason(Reason::AccountingRequestRefused)
        }
        BridgeFailure::ExportTooLarge => AppError::payload_too_large(ACCOUNTING_EXPORT_MAX_BYTES),
        BridgeFailure::Unreachable
        | BridgeFailure::Status(_)
        | BridgeFailure::TooLarge
        | BridgeFailure::Malformed => {
            AppError::service_unavailable("the accounting data service is unavailable")
                .with_reason(Reason::AccountingBridgeUnavailable)
        }
    }
}
