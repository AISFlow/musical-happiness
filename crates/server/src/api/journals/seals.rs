//! HTTP routes for journal entry revision diffs, immutable SHA-256 ELN revision sealing,
//! reviewer/PI counter-signs, and printable verification receipts.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::Problem;
use fvoci_model::wiki_seal::{
    CounterSignSealRequest, CreateRevisionSealRequest, SEAL_LIST_MAX, SealVerification,
    WikiRevisionDiff, WikiRevisionSeal,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{READ_DENIED, journal_entry_reached};
use crate::api::body::decode_object;
use crate::api::body_versions::version_number;
use crate::api::contract::params::{
    AcceptLanguage, JournalDiffFromVersion, JournalDiffToVersion, JournalEntryId, JournalId,
    JournalVersionNumber, MemberWorkspaceId, SealsBefore, SealsLimit,
};
use crate::api::contract::tag;
use crate::api::disposition::{Disposition, content_disposition};
use crate::api::items::{ItemOf, JournalEntryItem};
use crate::api::query::QueryParams;
use crate::api::workspace::InJournal;
use crate::api::{ApiResult, Delegated, Read, accept_language, created, json_response};
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

const SEAL_DENIED: &str = "access denied to seal a revision of the journal entry";
const COUNTER_SIGN_DENIED: &str = "access denied to counter-sign a revision seal";
const RECEIPT_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ListSealsQuery {
    before: String,
    limit: String,
}

impl ListSealsQuery {
    fn page(&self) -> Result<(Option<i64>, u32), AppError> {
        let before = if self.before.is_empty() {
            None
        } else {
            match self.before.parse::<i64>() {
                Ok(version) => Some(version),
                Err(error) => {
                    return Err(AppError::bad_request(format_args!(
                        "before must be a version number: {error}"
                    ))
                    .with_parameter("before"));
                }
            }
        };
        if self.limit.is_empty() {
            return Ok((before, SEAL_LIST_MAX));
        }
        match self.limit.parse::<u32>() {
            Ok(limit) if (1..=SEAL_LIST_MAX).contains(&limit) => Ok((before, limit)),
            _ => Err(AppError::bad_request(format_args!(
                "limit must be between 1 and {SEAL_LIST_MAX}"
            ))
            .with_parameter("limit")),
        }
    }
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_journal_entry_body_version_diff))
        .routes(routes!(handle_list_journal_entry_revision_seals))
        .routes(routes!(handle_seal_journal_entry_body_version))
        .routes(routes!(handle_verify_journal_entry_revision_seal))
        .routes(routes!(handle_counter_sign_journal_entry_revision_seal))
        .routes(routes!(handle_download_journal_entry_revision_seal_receipt))
}

/// Line-by-line Markdown diff between two kept revisions of a journal entry
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{fromVersion}/diff/{toVersion}",
    operation_id = "getJournalEntryBodyVersionDiff",
    tag = tag::JOURNALS,
    params(
        MemberWorkspaceId,
        JournalId,
        JournalEntryId,
        JournalDiffFromVersion,
        JournalDiffToVersion
    ),
    responses((status = 200, description = "Unified line-by-line Markdown diff.", body = WikiRevisionDiff)),
)]
async fn handle_get_journal_entry_body_version_diff(
    Delegated(InJournal(ws), ..): Delegated<Read, InJournal>,
    Path((_, journal_id, entry_id, from_version, to_version)): Path<(
        String,
        String,
        String,
        String,
        String,
    )>,
) -> ApiResult {
    let (_, entry) = journal_entry_reached(
        &ws,
        &journal_id,
        &entry_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let from = version_number(&from_version)?;
    let to = version_number(&to_version)?;
    let diff = ws.app.diff_page_body_versions(&entry.id, from, to).await?;
    Ok(json_response(&diff))
}

/// Immutable ELN revision seals on a journal entry
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/seals",
    operation_id = "listJournalEntryRevisionSeals",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, SealsBefore, SealsLimit),
    responses((status = 200, description = "Immutable seals recorded on the entry, newest first.", body = Vec<WikiRevisionSeal>)),
)]
async fn handle_list_journal_entry_revision_seals(
    Delegated(entry, ..): Delegated<Read, ItemOf<JournalEntryItem>>,
    QueryParams(query): QueryParams<ListSealsQuery>,
) -> ApiResult {
    let (before, limit) = query.page()?;
    let (_, found) = entry.reach(ContainerPermission::View, READ_DENIED).await?;
    let seals = entry
        .ws
        .app
        .list_page_revision_seals(&found.id, before, limit)
        .await?;
    Ok(json_response(&seals))
}

/// Seal a kept journal entry revision with an immutable SHA-256 digest
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal",
    operation_id = "sealJournalEntryBodyVersion",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, JournalVersionNumber),
    request_body = CreateRevisionSealRequest,
    responses(
        (status = 201, description = "The immutable revision seal.", body = WikiRevisionSeal),
        (status = 403, description = "Plan lacks `can_seal_revisions` or caller cannot edit.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Already sealed, missing attachment, or seal limit reached.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_seal_journal_entry_body_version(
    entry: ItemOf<JournalEntryItem>,
    body: Bytes,
) -> ApiResult {
    let (on, found) = entry
        .reach(ContainerPermission::ManageCards, SEAL_DENIED)
        .await?;
    let version = version_number(entry.path.version()?)?;
    let request: CreateRevisionSealRequest = if body.is_empty() {
        CreateRevisionSealRequest::default()
    } else {
        decode_object(&body)?
    };
    let seal = entry
        .ws
        .app
        .seal_page_body_version(
            on.container_id(),
            &found.id,
            version,
            on.user_id(),
            &request.note,
        )
        .await?;
    Ok(created(&seal))
}

/// Deterministically verify a sealed journal entry revision
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/verify",
    operation_id = "verifyJournalEntryRevisionSeal",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, JournalVersionNumber),
    responses((status = 200, description = "Deterministic verification result.", body = SealVerification)),
)]
async fn handle_verify_journal_entry_revision_seal(
    Delegated(entry, ..): Delegated<Read, ItemOf<JournalEntryItem>>,
) -> ApiResult {
    let (_, found) = entry.reach(ContainerPermission::View, READ_DENIED).await?;
    let version = version_number(entry.path.version()?)?;
    let verification = entry
        .ws
        .app
        .verify_page_revision_seal(&found.id, version)
        .await?;
    Ok(json_response(&verification))
}

/// Counter-sign a sealed journal entry revision as a reviewer or PI
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/sign-off",
    operation_id = "counterSignJournalEntryRevisionSeal",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, JournalVersionNumber),
    request_body = CounterSignSealRequest,
    responses(
        (status = 201, description = "Updated seal including the recorded counter-sign.", body = WikiRevisionSeal),
        (status = 403, description = "Plan lacks `can_seal_revisions`, caller cannot edit, or caller is the sealing author.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "This reviewer has already counter-signed this seal.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_counter_sign_journal_entry_revision_seal(
    entry: ItemOf<JournalEntryItem>,
    body: Bytes,
) -> ApiResult {
    let (on, found) = entry
        .reach(ContainerPermission::ManageCards, COUNTER_SIGN_DENIED)
        .await?;
    let version = version_number(entry.path.version()?)?;
    let request: CounterSignSealRequest = if body.is_empty() {
        CounterSignSealRequest::default()
    } else {
        decode_object(&body)?
    };
    let seal = entry
        .ws
        .app
        .counter_sign_page_revision_seal(&found.id, version, on.user_id(), &request.note)
        .await?;
    Ok(created(&seal))
}

/// Download a printable HTML verification receipt for a sealed journal entry revision
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/receipt",
    operation_id = "downloadJournalEntryRevisionSealReceipt",
    tag = tag::JOURNALS,
    params(
        MemberWorkspaceId,
        JournalId,
        JournalEntryId,
        JournalVersionNumber,
        AcceptLanguage
    ),
    responses((status = 200, description = "Printable HTML verification receipt.", body = String, content_type = "text/html")),
)]
async fn handle_download_journal_entry_revision_seal_receipt(
    Delegated(entry, ..): Delegated<Read, ItemOf<JournalEntryItem>>,
    headers: HeaderMap,
) -> ApiResult {
    let (on, found) = entry.reach(ContainerPermission::View, READ_DENIED).await?;
    let version = version_number(entry.path.version()?)?;
    let (filename, html) = entry
        .ws
        .app
        .page_revision_seal_receipt(
            on.container_id(),
            &found.id,
            version,
            on.user_id(),
            entry.ws.role,
            accept_language(&headers),
        )
        .await?;
    let disposition = content_disposition(Disposition::Attachment, &filename)?;
    let csp = HeaderValue::from_static(RECEIPT_CSP);
    let content_type = HeaderValue::from_static("text/html; charset=utf-8");
    let response = (
        StatusCode::OK,
        [
            (CONTENT_TYPE, content_type),
            (CONTENT_SECURITY_POLICY, csp),
            disposition,
        ],
        html,
    )
        .into_response();
    Ok(response)
}
