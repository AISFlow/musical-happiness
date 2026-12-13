//! Personal FSRS flashcard, source-jump, and bounded Anki `.tsv` HTTP endpoints.
//!
//! All routes live under `/w/{workspaceId}/learning/fsrs/...` behind [`InLinked`] so
//! session authentication, workspace membership, SSO policy, personal-space password
//! confirmation, and `ContainerKinds::LINKED` (Boards, Wikis, Courses; zero `Diary`
//! access) are uniformly enforced.

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, StatusCode};
use axum::response::IntoResponse as _;
use futures_util::stream;
use fvoci_model::fsrs::{
    AnkiImportResult, CreateFsrsCard, ExportableFsrsCard, FSRS_MAX_CARDS_PER_USER_WORKSPACE,
    FsrsCardFilter, FsrsCardList, FsrsCardView, FsrsExportCursor, FsrsSourceJump, FsrsSourceKind,
    ImportAnkiTsvRequest, PatchFsrsCard, ReviewFsrsCard, ReviewedFsrsCard, TsvBom,
    write_anki_tsv_header, write_anki_tsv_row,
};
use fvoci_model::is_id;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    FsrsCardId, FsrsDeckContainerId, FsrsDueOnly, FsrsExportBom, FsrsLimit, FsrsSourceKindParam,
    FsrsSourceTargetId, FsrsTagFilter, MemberWorkspaceId,
};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::query::{QueryParams, non_empty_opt};
use super::workspace::InLinked;
use super::{ApiResult, TRUE, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::auth::now_millis;
use crate::error::AppError;

const TSV_CONTENT_TYPE: &str = "text/tab-separated-values; charset=utf-8";
/// Maximum number of personal FSRS flashcards returned per `listFsrsCards` request.
pub(crate) const FSRS_LIST_MAX_LIMIT: u32 = 500;
const FSRS_EXPORT_PAGE_SIZE: i64 = 500;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ListFsrsQuery {
    due_only: String,
    deck_container_id: String,
    source_kind: String,
    source_target_id: String,
    tag: String,
    limit: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ExportFsrsQuery {
    deck_container_id: String,
    bom: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_fsrs_cards, handle_create_fsrs_card))
        .routes(routes!(handle_patch_fsrs_card, handle_delete_fsrs_card))
        .routes(routes!(handle_review_fsrs_card))
        .routes(routes!(handle_resolve_fsrs_card_source))
        .routes(routes!(handle_import_anki_tsv))
        .routes(routes!(handle_export_anki_tsv))
}

fn parse_list_filter(query: &ListFsrsQuery) -> Result<FsrsCardFilter, AppError> {
    let due_only = match query.due_only.as_str() {
        "" | "false" => false,
        TRUE => true,
        _ => {
            return Err(
                AppError::bad_request("dueOnly must be true or false").with_parameter("dueOnly")
            );
        }
    };
    let deck_container_id = non_empty_opt(&query.deck_container_id);
    if let Some(cid) = deck_container_id.as_deref()
        && !is_id(cid)
    {
        return Err(AppError::bad_request("deckContainerId must be a UUID")
            .with_parameter("deckContainerId"));
    }
    let source_kind = if query.source_kind.is_empty() {
        None
    } else {
        Some(
            query
                .source_kind
                .parse::<FsrsSourceKind>()
                .map_err(|error| {
                    AppError::bad_request(error.to_string()).with_parameter("sourceKind")
                })?,
        )
    };
    let source_target_id = non_empty_opt(&query.source_target_id);
    let tag = non_empty_opt(&query.tag);
    let limit = if query.limit.is_empty() {
        100
    } else {
        let parsed = query.limit.parse::<u32>().map_err(|_| {
            AppError::bad_request(format!("limit must be between 1 and {FSRS_LIST_MAX_LIMIT}"))
                .with_parameter("limit")
        })?;
        if !(1..=FSRS_LIST_MAX_LIMIT).contains(&parsed) {
            return Err(AppError::bad_request(format!(
                "limit must be between 1 and {FSRS_LIST_MAX_LIMIT}"
            ))
            .with_parameter("limit"));
        }
        parsed
    };
    Ok(FsrsCardFilter {
        due_only,
        deck_container_id,
        source_kind,
        source_target_id,
        tag,
        limit,
    })
}

/// List my FSRS flashcards in a workspace
///
/// Returns the caller's personal FSRS flashcards in the workspace ordered by `dueAt`
/// ascending, with backend-computed next-interval previews for `Again`, `Hard`, `Good`,
/// and `Easy`, workspace-wide `dueCount` and `totalCount`, and `canUseFsrs`. Existing
/// cards remain readable even after a plan downgrade.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/learning/fsrs/cards",
    operation_id = "listFsrsCards",
    tag = tag::COURSES,
    params(
        MemberWorkspaceId,
        FsrsDueOnly,
        FsrsDeckContainerId,
        FsrsSourceKindParam,
        FsrsSourceTargetId,
        FsrsTagFilter,
        FsrsLimit,
    ),
    responses((status = 200, description = "The caller's personal FSRS flashcards.", body = FsrsCardList)),
)]
async fn handle_list_fsrs_cards(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<ListFsrsQuery>,
) -> ApiResult {
    let filter = parse_list_filter(&query)?;
    let now = now_millis();
    let list = ws
        .app
        .list_my_fsrs_cards(&ws.workspace_id, &ws.caller.user_id, &filter, now)
        .await?;
    Ok(json_response(&list))
}

/// Create a personal FSRS flashcard
///
/// Creates a personal Q/A or `{{cloze}}` flashcard in the workspace, optionally anchored
/// to a readable wiki page, board card, study unit, attachment file (with `pageNumber`),
/// or forward-compatible academic paper anchor. Requires `can_use_fsrs` when entitlements
/// are enabled (`403 plan_limit` otherwise). Diaries can never be anchored.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/learning/fsrs/cards",
    operation_id = "createFsrsCard",
    tag = tag::COURSES,
    params(MemberWorkspaceId),
    request_body = CreateFsrsCard,
    responses((status = 201, description = "The created personal FSRS flashcard.", body = FsrsCardView)),
)]
async fn handle_create_fsrs_card(InLinked(ws): InLinked, body: Bytes) -> ApiResult {
    let request: CreateFsrsCard = decode_object(&body)?;
    let new = request.check_request()?;
    let now = now_millis();
    let card = ws
        .app
        .create_fsrs_card(&ws.workspace_id, &ws.caller.user_id, &new, now)
        .await?;
    Ok(created(&card))
}

/// Update a personal FSRS flashcard
///
/// Edits `front`, `back`, `clozeIndex`, or `tags` on one of the caller's personal FSRS
/// flashcards. Requires `can_use_fsrs` when entitlements are enabled.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/learning/fsrs/cards/{fsrsCardId}",
    operation_id = "patchFsrsCard",
    tag = tag::COURSES,
    params(MemberWorkspaceId, FsrsCardId),
    request_body = PatchFsrsCard,
    responses((status = 200, description = "The updated personal FSRS flashcard.", body = FsrsCardView)),
)]
async fn handle_patch_fsrs_card(
    InLinked(ws): InLinked,
    Path((_, card_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let patch: PatchFsrsCard = decode_object(&body)?;
    let now = now_millis();
    let card = ws
        .app
        .patch_fsrs_card(&ws.workspace_id, &ws.caller.user_id, &card_id, &patch, now)
        .await?;
    Ok(json_response(&card))
}

/// Delete a personal FSRS flashcard
///
/// Permanently deletes one of the caller's personal FSRS flashcards and its review log.
/// Always allowed even after a plan downgrade.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/learning/fsrs/cards/{fsrsCardId}",
    operation_id = "deleteFsrsCard",
    tag = tag::COURSES,
    params(MemberWorkspaceId, FsrsCardId),
    responses((status = 204, description = "The personal FSRS flashcard was deleted.")),
)]
async fn handle_delete_fsrs_card(
    InLinked(ws): InLinked,
    Path((_, card_id)): Path<(String, String)>,
) -> ApiResult {
    ws.app
        .delete_fsrs_card(&ws.workspace_id, &ws.caller.user_id, &card_id)
        .await?;
    Ok(no_content())
}

/// Submit an FSRS recall rating for a flashcard
///
/// Runs the deterministic pure-Rust FSRS-5 scheduler for `again`, `hard`, `good`, or
/// `easy`, atomically updates the card's scheduling state, appends a review log entry,
/// and returns the updated card with refreshed next-interval previews. Requires
/// `can_use_fsrs` when entitlements are enabled (`403 plan_limit` otherwise).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/learning/fsrs/cards/{fsrsCardId}/review",
    operation_id = "reviewFsrsCard",
    tag = tag::COURSES,
    params(MemberWorkspaceId, FsrsCardId),
    request_body = ReviewFsrsCard,
    responses((status = 200, description = "The updated flashcard and persisted review log.", body = ReviewedFsrsCard)),
)]
async fn handle_review_fsrs_card(
    InLinked(ws): InLinked,
    Path((_, card_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let request: ReviewFsrsCard = decode_object(&body)?;
    let reviewed = ws
        .app
        .review_fsrs_card(
            &ws.workspace_id,
            &ws.caller.user_id,
            &card_id,
            request.rating,
        )
        .await?;
    Ok(json_response(&reviewed))
}

/// Resolve a flashcard's 1-click source anchor with live permission verification
///
/// Re-verifies that the anchored wiki page, board card, study unit, file attachment, or
/// paper container still exists and remains readable by the caller. If the source was
/// deleted or access was revoked, returns `available: false` with `reason: "unavailable"`
/// without leaking hidden titles, quotes, or distinguishing deletion from revocation.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/learning/fsrs/cards/{fsrsCardId}/source",
    operation_id = "resolveFsrsCardSource",
    tag = tag::COURSES,
    params(MemberWorkspaceId, FsrsCardId),
    responses((status = 200, description = "Live permission-checked source jump target.", body = FsrsSourceJump)),
)]
async fn handle_resolve_fsrs_card_source(
    InLinked(ws): InLinked,
    Path((_, card_id)): Path<(String, String)>,
) -> ApiResult {
    let resolved = ws
        .app
        .resolve_fsrs_card_source(&ws.workspace_id, &ws.caller.user_id, &card_id)
        .await?;
    Ok(json_response(&resolved))
}

/// Import an Anki-compatible `.tsv` deck into personal FSRS flashcards
///
/// Parses Q/A and `{{cloze}}` rows under strict bounds (2 MiB, 2,000 rows, 6 columns per
/// row), strips HTML tags/scripts safely, and stores the cards atomically. Requires
/// `can_use_fsrs` when entitlements are enabled (`403 plan_limit` otherwise).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/learning/fsrs/import/tsv",
    operation_id = "importAnkiTsv",
    tag = tag::COURSES,
    params(MemberWorkspaceId),
    request_body = ImportAnkiTsvRequest,
    responses((status = 201, description = "Summary and created flashcards.", body = AnkiImportResult)),
)]
async fn handle_import_anki_tsv(InLinked(ws): InLinked, body: Bytes) -> ApiResult {
    let request: ImportAnkiTsvRequest = decode_object(&body)?;
    let now = now_millis();
    let result = ws
        .app
        .import_anki_tsv(&ws.workspace_id, &ws.caller.user_id, request, now)
        .await?;
    Ok(created(&result))
}

/// Export personal FSRS flashcards as an Anki-compatible `.tsv` file
///
/// Downloads the caller's personal Q/A and `{{cloze}}` flashcards in Anki `.tsv` format
/// with spreadsheet formula prefixes neutralized and optional UTF-8 BOM (`bom=true` by
/// default). Always allowed even after a plan downgrade.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/learning/fsrs/export/tsv",
    operation_id = "exportAnkiTsv",
    tag = tag::COURSES,
    params(MemberWorkspaceId, FsrsDeckContainerId, FsrsExportBom),
    responses((
        status = 200,
        description = "Anki-compatible tab-separated values deck export.",
        body = String,
        content_type = "text/tab-separated-values; charset=utf-8"
    )),
)]
async fn handle_export_anki_tsv(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<ExportFsrsQuery>,
) -> ApiResult {
    let deck_container_id = non_empty_opt(&query.deck_container_id);
    let bom = match query.bom.as_str() {
        "" | TRUE => TsvBom::WithBom,
        "false" => TsvBom::WithoutBom,
        _ => return Err(AppError::bad_request("bom must be true or false").with_parameter("bom")),
    };
    let filename = ws
        .app
        .prepare_anki_tsv_export(&ws.caller.user_id, deck_container_id.as_deref())
        .await?;
    let (disposition, value) = content_disposition(Disposition::Attachment, &filename)?;
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(TSV_CONTENT_TYPE)),
        (CACHE_CONTROL, HeaderValue::from_static("private, no-store")),
        (disposition, value),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    let state = ExportStreamState {
        app: ws.app,
        workspace_id: ws.workspace_id,
        user_id: ws.caller.user_id,
        deck_container_id,
        bom,
        cursor: None,
        remaining: i64::try_from(FSRS_MAX_CARDS_PER_USER_WORKSPACE).unwrap_or(20_000),
        header_sent: false,
        done: false,
    };
    let body_stream = stream::try_unfold(state, next_export_chunk);
    Ok((StatusCode::OK, headers, Body::from_stream(body_stream)).into_response())
}

struct ExportStreamState {
    app: App,
    workspace_id: String,
    user_id: String,
    deck_container_id: Option<String>,
    bom: TsvBom,
    cursor: Option<FsrsExportCursor>,
    remaining: i64,
    header_sent: bool,
    done: bool,
}

async fn next_export_chunk(
    mut state: ExportStreamState,
) -> Result<Option<(Bytes, ExportStreamState)>, std::io::Error> {
    if state.done {
        return Ok(None);
    }
    let page_limit = state.remaining.min(FSRS_EXPORT_PAGE_SIZE);
    let page = if page_limit > 0 {
        state
            .app
            .export_anki_tsv_page(
                &state.workspace_id,
                &state.user_id,
                state.deck_container_id.as_deref(),
                state.cursor.as_ref(),
                page_limit,
            )
            .await
            .map_err(|error| {
                tracing::warn!(%error, "streaming Anki TSV export failed");
                std::io::Error::other("Anki TSV export stream failed")
            })?
    } else {
        Vec::new()
    };

    if page.is_empty() && state.header_sent {
        return Ok(None);
    }

    let mut chunk = String::with_capacity(page.len().saturating_mul(160) + 128);
    if !state.header_sent {
        write_anki_tsv_header(&mut chunk, state.bom);
        state.header_sent = true;
    }
    for card in &page {
        let row = ExportableFsrsCard {
            card_kind: card.card_kind,
            front: &card.front,
            back: &card.back,
            cloze_index: card.cloze_index,
            tags: &card.tags,
        };
        write_anki_tsv_row(&mut chunk, &row);
    }
    let fetched = i64::try_from(page.len()).unwrap_or(0);
    state.remaining = state.remaining.saturating_sub(fetched);
    state.cursor = page.last().map(|card| FsrsExportCursor {
        created_at: card.created_at,
        id: card.id.clone(),
    });
    if fetched < page_limit || state.remaining == 0 {
        state.done = true;
    }
    Ok(Some((Bytes::from(chunk), state)))
}
