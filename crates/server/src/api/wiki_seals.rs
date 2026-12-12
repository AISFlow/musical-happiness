//! HTTP routes for wiki revision line diffs, immutable SHA-256 ELN revision seals
//! (`연구노트 시점 봉인`), reviewer/PI counter-signs (`점검자 확인`), and printable
//! verification receipts.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::wiki_seal::{
    CounterSignSealRequest, CreateRevisionSealRequest, SEAL_LIST_MAX, SealVerification,
    WikiRevisionDiff, WikiRevisionSeal,
};
use fvoci_model::{CleanFilename, Problem};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::body_versions::version_number;
use super::contract::params::{
    AcceptLanguage, MemberWorkspaceId, PageDiffFromVersion, PageDiffToVersion, PageId,
    PageVersionNumber, SealsBefore, SealsLimit, WikiId,
};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::items::{ItemOf, PageItem};
use super::query::QueryParams;
use super::wikis::{READ_DENIED, page_reached};
use super::workspace::InWiki;
use super::{ApiResult, Delegated, Read, accept_language, created, json_response};
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

const SEAL_DENIED: &str = "access denied to seal a revision of the page";
pub(super) const COUNTER_SIGN_DENIED: &str = "access denied to counter-sign a revision seal";
const RECEIPT_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// A page of a seal list: `before` a version, `limit` seals (a wiki page's and a journal
/// entry's alike).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListSealsQuery {
    before: String,
    limit: String,
}

impl ListSealsQuery {
    /// The version the page starts below, if one is named, and how many it holds.
    pub(super) fn page(&self) -> Result<(Option<i64>, u32), AppError> {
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
        .routes(routes!(handle_get_page_body_version_diff))
        .routes(routes!(handle_list_page_revision_seals))
        .routes(routes!(handle_seal_page_body_version))
        .routes(routes!(handle_verify_page_revision_seal))
        .routes(routes!(handle_counter_sign_page_revision_seal))
        .routes(routes!(handle_download_page_revision_seal_receipt))
}

/// Line-by-line Markdown diff between two kept revisions of a wiki page
///
/// Compares the Markdown rendering of the kept versions `fromVersion` and `toVersion`,
/// returning unified diff hunks (`equal`, `added`, `removed`).
/// For whoever reads the wiki; 404 when either revision is missing.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/body-versions/{fromVersion}/diff/{toVersion}",
    operation_id = "getPageBodyVersionDiff",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, PageDiffFromVersion, PageDiffToVersion),
    responses((status = 200, description = "Unified line-by-line Markdown diff between the two kept revisions.", body = WikiRevisionDiff)),
)]
async fn handle_get_page_body_version_diff(
    Delegated(InWiki(ws), ..): Delegated<Read, InWiki>,
    Path((_, wiki_id, page_id, from_version, to_version)): Path<(
        String,
        String,
        String,
        String,
        String,
    )>,
) -> ApiResult {
    let (_, page) = page_reached(
        &ws,
        &wiki_id,
        &page_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let from = version_number(&from_version)?;
    let to = version_number(&to_version)?;
    let diff = ws.app.diff_page_body_versions(&page.id, from, to).await?;
    Ok(json_response(&diff))
}

/// Immutable ELN revision seals on a wiki page
///
/// Lists the SHA-256 timestamp seals recorded on this page with their reviewer/PI
/// counter-signs, newest revision first, a page at a time: up to `limit`, below the
/// version `before`. Readable across all plans so audit history never degrades after a
/// plan change.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/seals",
    operation_id = "listPageRevisionSeals",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, SealsBefore, SealsLimit),
    responses((status = 200, description = "Immutable seals recorded on the page, newest first.", body = Vec<WikiRevisionSeal>)),
)]
async fn handle_list_page_revision_seals(
    Delegated(page, ..): Delegated<Read, ItemOf<PageItem>>,
    QueryParams(query): QueryParams<ListSealsQuery>,
) -> ApiResult {
    let (before, limit) = query.page()?;
    let (_, found) = page.reach(ContainerPermission::View, READ_DENIED).await?;
    let seals = page
        .ws
        .app
        .list_page_revision_seals(&found.id, before, limit)
        .await?;
    Ok(json_response(&seals))
}

/// Seal a kept wiki page revision with an immutable SHA-256 digest
///
/// Computes and appends an immutable `SHA-256` timestamp seal covering the organization,
/// wiki, page and version, the revision's stored body as canonical NFC JSON, each
/// attachment's sealed file version and SHA-256, the UTC timestamp, and the author.
/// Requires `can_seal_revisions` (`403 plan_limit` when disabled). A page holds at most
/// 500 seals (`409 seal_limit`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal",
    operation_id = "sealPageBodyVersion",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, PageVersionNumber),
    request_body = CreateRevisionSealRequest,
    responses(
        (status = 201, description = "The immutable revision seal.", body = WikiRevisionSeal),
        (status = 403, description = "Plan does not include `can_seal_revisions` (`plan_limit`) or caller cannot edit the wiki.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Revision is already sealed, references a missing attachment, or the page holds as many seals as it may (`seal_limit`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_seal_page_body_version(page: ItemOf<PageItem>, body: Bytes) -> ApiResult {
    let (on, found) = page
        .reach(ContainerPermission::ManageCards, SEAL_DENIED)
        .await?;
    let version = version_number(page.path.version()?)?;
    let request: CreateRevisionSealRequest = optional_request(&body)?;
    let seal = page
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

/// Deterministically verify a sealed wiki page revision
///
/// Recomputes the canonical `SHA-256` digest from the stored revision body and the sealed
/// attachment versions' bytes, and confirms whether it still matches the immutable seal.
/// A later version of an attachment leaves the seal verifiable. Available on all plans.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/verify",
    operation_id = "verifyPageRevisionSeal",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, PageVersionNumber),
    responses((status = 200, description = "Deterministic verification result.", body = SealVerification)),
)]
async fn handle_verify_page_revision_seal(
    Delegated(page, ..): Delegated<Read, ItemOf<PageItem>>,
) -> ApiResult {
    let (_, found) = page.reach(ContainerPermission::View, READ_DENIED).await?;
    let version = version_number(page.path.version()?)?;
    let verification = page
        .ws
        .app
        .verify_page_revision_seal(&found.id, version)
        .await?;
    Ok(json_response(&verification))
}

/// Counter-sign a sealed wiki revision as a reviewer or PI
///
/// Records an immutable append-only reviewer/PI counter-sign (`점검자 확인`) distinct from
/// the sealing author. Requires `can_seal_revisions` (`403 plan_limit` when disabled).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/sign-off",
    operation_id = "counterSignPageRevisionSeal",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, PageVersionNumber),
    request_body = CounterSignSealRequest,
    responses(
        (status = 201, description = "Updated seal including the recorded counter-sign.", body = WikiRevisionSeal),
        (status = 403, description = "Plan lacks `can_seal_revisions`, caller cannot edit the wiki, or caller is the sealing author.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "This reviewer has already counter-signed this seal.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_counter_sign_page_revision_seal(page: ItemOf<PageItem>, body: Bytes) -> ApiResult {
    let (on, found) = page
        .reach(ContainerPermission::ManageCards, COUNTER_SIGN_DENIED)
        .await?;
    let version = version_number(page.path.version()?)?;
    let request: CounterSignSealRequest = optional_request(&body)?;
    let seal = page
        .ws
        .app
        .counter_sign_page_revision_seal(&found.id, version, on.user_id(), &request.note)
        .await?;
    Ok(created(&seal))
}

/// Download a printable HTML verification receipt for a sealed revision
///
/// Re-verifies the seal and returns a self-contained HTML receipt with RFC 6266/8187
/// `Content-Disposition` attachment headers. Available on all plans.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/receipt",
    operation_id = "downloadPageRevisionSealReceipt",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId, PageVersionNumber, AcceptLanguage),
    responses((status = 200, description = "Printable HTML verification receipt.", body = String, content_type = "text/html")),
)]
async fn handle_download_page_revision_seal_receipt(
    Delegated(page, ..): Delegated<Read, ItemOf<PageItem>>,
    headers: HeaderMap,
) -> ApiResult {
    let (on, found) = page.reach(ContainerPermission::View, READ_DENIED).await?;
    let version = version_number(page.path.version()?)?;
    let (filename, html) = page
        .ws
        .app
        .page_revision_seal_receipt(
            on.container_id(),
            &found.id,
            version,
            on.user_id(),
            page.ws.role,
            accept_language(&headers),
        )
        .await?;
    receipt(&filename, html)
}

/// A seal's request from `body`, or the default one where the body is empty.
pub(super) fn optional_request<T: Default + DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    if body.is_empty() {
        Ok(T::default())
    } else {
        decode_object(body)
    }
}

/// A verification receipt `html` as a download named `filename`, which may run nothing.
pub(super) fn receipt(filename: &CleanFilename, html: String) -> ApiResult {
    let disposition = content_disposition(Disposition::Attachment, filename)?;
    let csp = HeaderValue::from_static(RECEIPT_CSP);
    let content_type = HeaderValue::from_static("text/html; charset=utf-8");
    let headers = [
        (CONTENT_TYPE, content_type),
        (CONTENT_SECURITY_POLICY, csp),
        disposition,
    ];
    Ok((StatusCode::OK, headers, html).into_response())
}
