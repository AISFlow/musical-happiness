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
mod export;

use bytes::Bytes;
use fvoci_model::accounting_data::{
    ACCOUNTING_EXPORT_MAX_BYTES, AccountingExtraction, AccountingLineageRequest,
    AccountingPreviewRequest,
};
use serde::Serialize;

pub(crate) use self::bridge::AccountingBridge;
use self::bridge::{
    BridgeDocument, BridgeFailure, LARGE_ANSWER_BYTES, LINEAGE_ANSWER_BYTES, PREVIEW_DEADLINE,
    SHORT_DEADLINE, SMALL_ANSWER_BYTES,
};
use self::concurrency::BridgeSlot;
use super::App;
use crate::error::AppError;

/// The code of the service's refusal of its current release where it has none built.
const NO_RELEASE: &str = "no_release";

/// What a preview sends the service.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewAsk<'a> {
    #[serde(flatten)]
    extraction: &'a AccountingExtraction,
    limit: u32,
    allow_licensed: bool,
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
    /// none built (its 404 `no_release`, and no other answer).
    ///
    /// # Errors
    ///
    /// Returns 429 if concurrency caps are exceeded, or 503 if the configured service fails.
    pub(crate) async fn accounting_status(&self, user_id: &str) -> Result<Bytes, AppError> {
        let Some(bridge) = self.inner.accounting.as_ref() else {
            return Ok(Bytes::from_static(b"{\"configured\":false}"));
        };
        // Two calls go out at once, and each counts against the caps.
        let _health_slot = self.acquire_bridge_slot(bridge, user_id)?;
        let _release_slot = self.acquire_bridge_slot(bridge, user_id)?;
        let health = bridge.read("/v1/health", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let release = bridge.read("/v1/releases/current", SHORT_DEADLINE, SMALL_ANSWER_BYTES);
        let (health, release) = tokio::join!(health, release);
        let health = health.map_err(status_error)?.into_bytes();
        let release = match release {
            Ok(release) => Some(release.into_bytes()),
            Err(BridgeFailure::Refused(404, Some(code))) if code == NO_RELEASE => None,
            Err(failure) => return Err(status_error(failure)),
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

/// The error of a failed read of the status: the service refusing a read that asks
/// nothing of the asker is the service failing (503), never a refused extraction.
fn status_error(failure: BridgeFailure) -> AppError {
    bridge_error(match failure {
        BridgeFailure::Refused(status, _) => BridgeFailure::Status(status),
        other => other,
    })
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
