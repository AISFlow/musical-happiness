//! An export of the accounting data module: the extraction streamed from the service into
//! a blob sink, then, once the asker's reach is read again, stored with a board of the
//! workspace as a new file, card, and attachment in one transaction.
//!
//! The blob is committed with its storage reservation still holding its bytes, and the
//! reservation is settled in the transaction that writes the file: until then the bytes
//! count as reserved, so that no recount of the organization's storage from its rows
//! loses them. From the blob's commit to the file's, one tracked task owns both, which
//! the request's cancellation does not stop.

use std::time::Duration;

use fvoci_model::accounting_data::{
    ACCOUNTING_EXPORT_MAX_BYTES, AccountingExportFormat, AccountingExportRequest,
    AccountingExtraction,
};
use fvoci_model::{CleanFilename, ContainerKind, FileRecord, new_id};
use fvoci_store::SettleReservation;
use serde::Serialize;

use super::bridge::BridgeFailure;
use super::bridge_error;
use crate::app::blob_sink::{BlobCapture, HeldBlob, StreamingBlobSink};
use crate::app::changes::Changes;
use crate::app::files::{apply_text_extraction, stored_extension};
use crate::app::{App, ChangeNotification};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::{AppError, ErrorKind};
use crate::metrics::UploadAbortReason;
use crate::permissions::ContainerPermission;

/// What may not store an export on the board it names.
const EXPORT_DENIED: &str = "access denied to add files to the board";

/// How many times a held export blob is released before it is left to the expiry of its
/// reservation.
const RELEASE_ATTEMPTS: u32 = 3;

/// The pause before a release of a held export blob is tried again, doubled each time.
const RELEASE_BACKOFF: Duration = Duration::from_millis(200);

/// What an export sends the service.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportAsk<'a> {
    #[serde(flatten)]
    extraction: &'a AccountingExtraction,
    format: AccountingExportFormat,
    allow_licensed: bool,
}

/// What the service said of an export, besides its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExportFacts {
    release_id: String,
    license_class: String,
    spec_sha256: String,
    rows: Option<u64>,
}

/// An extraction streamed whole from the service into a blob sink, not committed yet:
/// dropped or given up, it leaves nothing behind.
pub(crate) struct StreamedExport {
    sink: StreamingBlobSink,
    size: u64,
    facts: ExportFacts,
}

impl StreamedExport {
    /// Gives up the streamed bytes and their storage reservation.
    pub(crate) async fn give_up(self) {
        self.sink.abort_with_reason(UploadAbortReason::Error).await;
    }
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

/// Drop-safe guard of a blob committed with [`StreamingBlobSink::finish_held`] before
/// the atomic commit of its `files`, card, and attachment rows: settled with them, or
/// released with its reservation on any failure.
#[must_use = "a held export blob must be settled on commit or released on failure"]
struct StagedExportBlob {
    app: App,
    /// The blob and the reservation that holds its bytes.
    held: Option<(String, String)>,
}

impl StagedExportBlob {
    fn new(app: App, blob_id: &str, reservation_id: &str) -> Self {
        Self {
            app,
            held: Some((blob_id.to_owned(), reservation_id.to_owned())),
        }
    }

    fn settle(mut self) {
        self.held = None;
    }

    async fn give_up(mut self) {
        if let Some(held) = self.held.take() {
            release_held_export(&self.app, held).await;
        }
    }
}

impl Drop for StagedExportBlob {
    fn drop(&mut self) {
        let Some(held) = self.held.take() else {
            return;
        };
        let app = self.app.clone();
        if tokio::runtime::Handle::try_current().is_ok() {
            drop(self.app.spawn_tracked(async move {
                release_held_export(&app, held).await;
            }));
        }
    }
}

/// Releases a held export blob and its reservation, trying again on failure: each try
/// gives the blob's reference back only with the reservation, so a try whose commit was
/// done but not answered makes the next one change nothing. One that fails every time
/// leaves the reservation to expire, which gives the bytes back, and the reference, logged.
async fn release_held_export(app: &App, (blob_id, reservation_id): (String, String)) {
    let mut pause = RELEASE_BACKOFF;
    for attempt in 1..=RELEASE_ATTEMPTS {
        match app
            .store()
            .release_held_blob(&blob_id, &reservation_id)
            .await
        {
            Ok(zeroed_paths) => {
                for path in zeroed_paths {
                    if !app.remove_doomed_now(&path).await {
                        tracing::debug!(path, "released export blob deferred to housekeeping");
                    }
                }
                return;
            }
            Err(error) if attempt < RELEASE_ATTEMPTS => {
                tracing::warn!(%error, attempt, "releasing a held export blob failed; trying again");
                tokio::time::sleep(pause).await;
                pause = pause.saturating_mul(2);
            }
            Err(error) => {
                tracing::error!(
                    %error,
                    blob_id,
                    reservation_id,
                    "releasing a held export blob failed; its reservation expires, its reference stays"
                );
            }
        }
    }
}

impl App {
    /// Streams `request`'s extraction from the service into a blob sink, holding a bridge
    /// slot while it does, and commits nothing: [`App::accounting_store_export`] does.
    ///
    /// # Errors
    ///
    /// Returns 400 (bridge refusal), 413, 429, 503, or 507.
    pub(crate) async fn accounting_stream_export(
        &self,
        user_id: &str,
        request: &AccountingExportRequest,
    ) -> Result<StreamedExport, AppError> {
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
        let facts = ExportFacts {
            release_id: export.release_id,
            license_class: export.license_class,
            spec_sha256: export.spec_sha256,
            rows: export.rows,
        };
        Ok(StreamedExport { sink, size, facts })
    }

    /// Commits `streamed` as the file `name` of the board `board_id` in `workspace_id`,
    /// with a new card it is attached to, in one transaction, once the user's fresh reach
    /// of the board and the board's being a live non-template one are read again. The
    /// blob's commit, those reads and the transaction run in one tracked task: cancelling
    /// the request does not stop them, and any failure releases the blob and its bytes.
    ///
    /// # Errors
    ///
    /// Returns 400 (`too_many_cards`), 403, 404, or 507.
    pub(crate) async fn accounting_store_export(
        &self,
        workspace_id: &str,
        user_id: &str,
        board_id: &str,
        streamed: StreamedExport,
        name: &CleanFilename,
    ) -> Result<StoredExtraction, AppError> {
        let StreamedExport { sink, size, facts } = streamed;
        let extension = stored_extension(name.as_str());
        let stored_name = format!("{}{extension}", new_secret());
        let mut record = FileRecord {
            id: new_id(),
            container_id: board_id.to_owned(),
            stored_name: stored_name.clone(),
            name: name.as_str().to_owned(),
            extension,
            size: 0,
            path: String::new(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: user_id.to_owned(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: None,
        };
        let app = self.clone();
        let workspace_id = workspace_id.to_owned();
        let user_id = user_id.to_owned();
        let committed = self.spawn_tracked(async move {
            let HeldBlob {
                outcome,
                reservation_id,
                cap,
            } = sink.finish_held().await?;
            let staged = StagedExportBlob::new(app.clone(), &outcome.blob.blob_id, &reservation_id);
            record.size = outcome.blob.size;
            record.path = outcome.blob.path();
            record.blob_id = Some(outcome.blob.blob_id);
            apply_text_extraction(&mut record, outcome.extraction);
            let target = ExportTarget {
                workspace_id: &workspace_id,
                user_id: &user_id,
                record: &record,
            };
            let reservation = SettleReservation::new(&reservation_id, cap);
            commit_staged_export(&app, staged, reservation, target).await
        });
        let card_id = match committed.await {
            Ok(result) => result?,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => return Err(AppError::internal("the export commit was cancelled")),
        };
        Ok(StoredExtraction {
            file_id: stored_name,
            card_id,
            size,
            release_id: facts.release_id,
            license_class: facts.license_class,
            spec_sha256: facts.spec_sha256,
            rows: facts.rows,
        })
    }
}

/// Where a held export is committed: the workspace, the user, and the file to write on
/// the board it names.
#[derive(Clone, Copy)]
struct ExportTarget<'a> {
    workspace_id: &'a str,
    user_id: &'a str,
    record: &'a FileRecord,
}

/// Re-verifies fresh board authorization (clearing cached actor facts from before the
/// stream), confirms the module is still enabled and the board is a live non-template
/// board of the workspace, and commits the file, card, and attachment atomically with
/// `reservation`, which holds the file's bytes, settled. Releases `staged` immediately on
/// any error so no blob or storage quota is ever orphaned.
async fn commit_staged_export(
    app: &App,
    staged: StagedExportBlob,
    reservation: SettleReservation<'_>,
    target: ExportTarget<'_>,
) -> Result<String, AppError> {
    let ExportTarget {
        workspace_id,
        user_id,
        record,
    } = target;
    let board_id = record.container_id.as_str();
    let fresh_app = app.in_workspace(workspace_id);
    let checked = check_fresh_reach(&fresh_app, workspace_id, user_id, board_id).await;
    if let Err(error) = checked {
        staged.give_up().await;
        return Err(error);
    }
    let committed = {
        let _structure = fresh_app
            .collab()
            .changing_structure(&fresh_app, board_id)
            .await;
        fresh_app
            .store_telling(ChangeNotification::Send)
            .commit_exported_card_file(workspace_id, board_id, record, user_id, reservation)
            .await
    };
    let exported = match committed {
        Ok(exported) => exported,
        Err(error) => {
            if error.is_commit_outcome_unknown() {
                tracing::warn!("keeping held blob after an unknown commit outcome");
                staged.settle();
            } else {
                staged.give_up().await;
            }
            return Err(error.into());
        }
    };
    staged.settle();
    let card_id = exported.card.id.clone();
    let told = [exported.card, exported.attachment]
        .into_iter()
        .chain(exported.automated);
    fresh_app.tell(Changes::in_workspace(workspace_id).changed(told));
    Ok(card_id)
}

/// Refuses an export the module or the user's fresh reach of the board no longer allows:
/// 404 as for no route where the module is off, 403 without the right to manage the
/// board's cards, and 404 for a board that is no live non-template one of the workspace.
async fn check_fresh_reach(
    fresh_app: &App,
    workspace_id: &str,
    user_id: &str,
    board_id: &str,
) -> Result<(), AppError> {
    if !fresh_app.accounting_enabled().await? {
        return Err(AppError::not_found("route"));
    }
    let fresh_on = fresh_app.reach(user_id, board_id).await?;
    fresh_on.require(ContainerPermission::ManageCards, EXPORT_DENIED)?;
    let is_live_board = fresh_on.container().is_some_and(|board| {
        board.kind == ContainerKind::Board
            && !board.is_template
            && board.workspace_id == workspace_id
    });
    if !is_live_board {
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    Ok(())
}
