//! The accounting data module of a workspace (`/api/v1/w/{workspaceId}/accounting-data`):
//! on only for an organization the server's operator turned it on for
//! (`organizations.secret_accounting_enabled`), and a read-only bridge to the operator's
//! accounting data service ([`AccountingBridge`]).
//!
//! What goes to the service is the extraction a request describes and nothing else: no
//! identifier of the user, the workspace or the organization, and nothing of what is
//! written in boards, wikis, personal spaces or diaries. What comes back is passed on as
//! the service answered it, or, for an export, stored atomically with a board of the
//! workspace as a new file, card, and attachment.

mod bridge;
mod concurrency;

use bytes::Bytes;
use fvoci_model::accounting_data::{
    ACCOUNTING_EXPORT_MAX_BYTES, AccountingExportFormat, AccountingExportRequest,
    AccountingExtraction, AccountingLineageRequest, AccountingPreviewRequest,
};
use fvoci_model::{CleanFilename, ContainerKind, FileRecord, new_id};
use serde::Serialize;

pub(crate) use self::bridge::AccountingBridge;
use self::bridge::{
    BridgeDocument, BridgeFailure, LARGE_ANSWER_BYTES, LINEAGE_ANSWER_BYTES, PREVIEW_DEADLINE,
    SHORT_DEADLINE, SMALL_ANSWER_BYTES,
};
use self::concurrency::BridgeSlot;
use super::blob_sink::{BlobCapture, StreamingBlobSink};
use super::changes::Changes;
use super::files::{apply_text_extraction, stored_extension};
use super::{App, ChangeNotification};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::{AppError, ErrorKind};
use crate::metrics::UploadAbortReason;
use crate::permissions::ContainerPermission;

/// What may not store an export on the board it names.
const EXPORT_DENIED: &str = "access denied to add files to the board";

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

/// An extraction stored atomically as a file, card, and attachment of a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredExtraction {
    /// The file's stored identifier.
    pub(crate) file_id: String,
    /// The card created with the file attached.
    pub(crate) card_id: String,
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

/// Drop-safe rollback guard for a blob committed via [`StreamingBlobSink::finish_staged`]
/// before the atomic database commit of its `files`, card, and attachment rows.
#[must_use = "staged export blob must be settled on commit or released on failure"]
struct StagedExportBlob {
    app: App,
    blob: Option<(String, i64)>,
}

impl StagedExportBlob {
    fn new(app: App, blob_id: String, size: i64) -> Self {
        Self {
            app,
            blob: Some((blob_id, size)),
        }
    }

    fn settle(mut self) {
        self.blob = None;
    }

    async fn give_up(mut self) {
        if let Some(blob) = self.blob.take() {
            release_export_blob(&self.app, blob).await;
        }
    }
}

impl Drop for StagedExportBlob {
    fn drop(&mut self) {
        let Some(blob) = self.blob.take() else {
            return;
        };
        let app = self.app.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                release_export_blob(&app, blob).await;
            });
        }
    }
}

async fn release_export_blob(app: &App, blob: (String, i64)) {
    match app.store().release_staged_blobs(&[blob]).await {
        Ok(zeroed_paths) => {
            for path in zeroed_paths {
                if !app.remove_doomed_now(&path).await {
                    tracing::debug!(path, "released export blob deferred to housekeeping");
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, "failed to release staged accounting export blob");
        }
    }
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
    /// Returns 429 if concurrency caps are exceeded, or 503 if the configured service fails.
    pub(crate) async fn accounting_status(&self, user_id: &str) -> Result<Bytes, AppError> {
        let Some(bridge) = self.inner.accounting.as_ref() else {
            return Ok(Bytes::from_static(b"{\"configured\":false}"));
        };
        let _slot = self.acquire_bridge_slot(bridge, user_id)?;
        let health = bridge.read("/v1/health", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let release = bridge.read("/v1/releases/current", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let (health, release) = tokio::join!(health, release);
        let health = health.map_err(bridge_error)?.into_bytes();
        let release = match release {
            Ok(release) => Some(release.into_bytes()),
            Err(BridgeFailure::Refused(404, _)) => None,
            Err(failure) => return Err(bridge_error(failure)),
        };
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
    /// Returns 429 if concurrency caps are exceeded, or 503 if not configured or failed.
    pub(crate) async fn accounting_dictionary(&self, user_id: &str) -> Result<Bytes, AppError> {
        let bridge = self.accounting_bridge()?;
        let _slot = self.acquire_bridge_slot(bridge, user_id)?;
        let document = bridge
            .read("/v1/dictionary", SHORT_DEADLINE, LARGE_ANSWER_BYTES)
            .await;
        Ok(document.map_err(bridge_error)?.into_bytes())
    }

    /// A preview of `request`'s extraction, as the service answered it.
    ///
    /// # Errors
    ///
    /// Returns 400 if the service refused the extraction, 429 if busy, or 503 on failure.
    pub(crate) async fn accounting_preview(
        &self,
        user_id: &str,
        request: &AccountingPreviewRequest,
    ) -> Result<Bytes, AppError> {
        let bridge = self.accounting_bridge()?;
        let _slot = self.acquire_bridge_slot(bridge, user_id)?;
        let ask = PreviewAsk {
            extraction: &request.extraction,
            limit: request.limit,
            allow_licensed: request.allow_licensed,
        };
        let document = bridge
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
        user_id: &str,
        request: &AccountingLineageRequest,
    ) -> Result<Bytes, AppError> {
        let bridge = self.accounting_bridge()?;
        let _slot = self.acquire_bridge_slot(bridge, user_id)?;
        let document: Result<BridgeDocument, BridgeFailure> = bridge
            .ask(
                "/v1/lineage/resolve",
                request,
                SHORT_DEADLINE,
                LINEAGE_ANSWER_BYTES,
            )
            .await;
        Ok(document.map_err(bridge_error)?.into_bytes())
    }

    /// Streams `request`'s extraction from the service into a staged blob, re-verifies
    /// fresh board authorization and non-template status, and atomically commits the
    /// `files` row, card block, and attachment block in a single store transaction. Any
    /// failure rolls back and releases the staged blob and org storage quota immediately.
    ///
    /// # Errors
    ///
    /// Returns 400 (`too_many_cards` or bridge refusal), 403, 404, 413, 429, 503, or 507.
    pub(crate) async fn accounting_export(
        &self,
        workspace_id: &str,
        user_id: &str,
        request: &AccountingExportRequest,
        name: &CleanFilename,
    ) -> Result<StoredExtraction, AppError> {
        let (staged, outcome, size, export_meta) =
            self.stream_export_to_staged_blob(user_id, request).await?;
        let extension = stored_extension(name.as_str());
        let stored_name = format!("{}{extension}", new_secret());
        let mut record = FileRecord {
            id: new_id(),
            container_id: request.container_id.clone(),
            stored_name: stored_name.clone(),
            name: name.as_str().to_owned(),
            extension,
            size: outcome.blob.size,
            path: outcome.blob.path(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: user_id.to_owned(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: Some(outcome.blob.blob_id.clone()),
        };
        apply_text_extraction(&mut record, outcome.extraction);

        let app = self.clone();
        let workspace_id = workspace_id.to_owned();
        let user_id = user_id.to_owned();
        let board_id = request.container_id.clone();
        let commit = self
            .spawn_tracked(async move {
                commit_staged_export(&app, staged, &workspace_id, &board_id, &user_id, &record)
                    .await
            })
            .await;
        let card_id = match commit {
            Ok(result) => result?,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => return Err(AppError::internal("the export commit was cancelled")),
        };
        let (release_id, license_class, spec_sha256, rows) = export_meta;
        Ok(StoredExtraction {
            file_id: stored_name,
            card_id,
            size,
            release_id,
            license_class,
            spec_sha256,
            rows,
        })
    }

    async fn stream_export_to_staged_blob(
        &self,
        user_id: &str,
        request: &AccountingExportRequest,
    ) -> Result<
        (
            StagedExportBlob,
            super::blob_sink::StagedBlobOutcome,
            u64,
            (String, String, String, Option<u64>),
        ),
        AppError,
    > {
        let bridge = self.accounting_bridge()?;
        let _slot = self.acquire_bridge_slot(bridge, user_id)?;
        let ask = ExportAsk {
            extraction: &request.extraction,
            format: request.format,
            allow_licensed: request.allow_licensed,
        };
        let mut export = bridge.export(&ask).await.map_err(bridge_error)?;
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
            if let Err(error) = sink.write(&chunk).await {
                // Upstream exceeding its own declared Content-Length is a bridge fault.
                return Err(if error.kind() == ErrorKind::BadRequest {
                    bridge_error(BridgeFailure::Malformed)
                } else {
                    error
                });
            }
        }
        let outcome = sink.finish_staged().await?;
        let guard = StagedExportBlob::new(
            self.clone(),
            outcome.blob.blob_id.clone(),
            outcome.blob.size,
        );
        Ok((
            guard,
            outcome,
            size,
            (
                export.release_id,
                export.license_class,
                export.spec_sha256,
                export.rows,
            ),
        ))
    }

    fn accounting_bridge(&self) -> Result<&AccountingBridge, AppError> {
        self.inner.accounting.as_ref().ok_or_else(|| {
            AppError::service_unavailable("the accounting data service is not configured")
        })
    }

    fn acquire_bridge_slot(
        &self,
        bridge: &AccountingBridge,
        user_id: &str,
    ) -> Result<BridgeSlot, AppError> {
        let org_id = self
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("accounting handle names no organization"))?;
        bridge.try_acquire(&org_id, user_id)
    }
}

/// Re-verifies fresh board authorization (clearing cached actor facts from before the
/// stream), confirms the module is still enabled and the board is a live non-template
/// board in `workspace_id`, and commits `file`, card, and attachment atomically. Releases
/// `staged` immediately on any error so no blob or storage quota is ever orphaned.
async fn commit_staged_export(
    app: &App,
    staged: StagedExportBlob,
    workspace_id: &str,
    board_id: &str,
    user_id: &str,
    record: &FileRecord,
) -> Result<String, AppError> {
    let fresh_app = app.in_workspace(workspace_id);
    let enabled = match fresh_app.accounting_enabled().await {
        Ok(enabled) => enabled,
        Err(error) => {
            staged.give_up().await;
            return Err(error);
        }
    };
    if !enabled {
        staged.give_up().await;
        return Err(AppError::not_found("route"));
    }
    let fresh_on = match fresh_app.reach(user_id, board_id).await {
        Ok(on) => on,
        Err(error) => {
            staged.give_up().await;
            return Err(error);
        }
    };
    if let Err(error) = fresh_on.require(ContainerPermission::ManageCards, EXPORT_DENIED) {
        staged.give_up().await;
        return Err(error);
    }
    let is_live_board = fresh_on.container().is_some_and(|board| {
        board.kind == ContainerKind::Board
            && !board.is_template
            && board.workspace_id == workspace_id
    });
    if !is_live_board {
        staged.give_up().await;
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    let committed = {
        let _structure = fresh_app
            .collab()
            .changing_structure(&fresh_app, board_id)
            .await;
        fresh_app
            .store_telling(ChangeNotification::Send)
            .commit_exported_card_file(workspace_id, board_id, record, user_id)
            .await
    };
    let (card, attachment) = match committed {
        Ok(pair) => pair,
        Err(error) => {
            staged.give_up().await;
            return Err(error.into());
        }
    };
    staged.settle();
    fresh_app.tell(Changes::in_workspace(workspace_id).changed([card.clone(), attachment]));
    Ok(card.id)
}

/// The error the asker gets of a failed call: nothing of the service's answer, its
/// address or its token, which only the log names by kind. Reuses generic existing
/// problem types (`bad-request`, `payload-too-large`, `service-unavailable`) so nothing
/// about the secret module appears in `/problems`.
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
        }
        BridgeFailure::ExportTooLarge => AppError::payload_too_large(ACCOUNTING_EXPORT_MAX_BYTES),
        BridgeFailure::Unreachable
        | BridgeFailure::Status(_)
        | BridgeFailure::TooLarge
        | BridgeFailure::Malformed => {
            AppError::service_unavailable("the accounting data service is unavailable")
        }
    }
}
