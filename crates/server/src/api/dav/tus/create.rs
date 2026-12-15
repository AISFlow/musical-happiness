//! Creation and cancellation-safe inline `creation-with-upload` execution for WebDAV TUS
//! (`POST` on a target collection).

use axum::body::Body;
use axum::http::header::{ETAG, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavWriteGuard;
use fvoci_model::{Sha256Digest, UploadPurpose, new_id};
use fvoci_webdav::EntityTag;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::DavTusMetadata;
use crate::api::dav::DavContext;
use crate::api::dav::origin::ExternalOrigin;
use crate::api::limits::discard;
use crate::api::uploads::headers::{
    HDR_TUS_RESUMABLE, HDR_UPLOAD_EXPIRES, HDR_UPLOAD_OFFSET, header_value, http_date_header,
    is_offset_octet_stream, optional_content_length, parse_optional_checksum,
};
use crate::app::dav::DavEmptyResource;
use crate::app::{App, TUS_RESUMABLE, TusCreateRequest, TusPatchAt};
use crate::error::AppError;

pub(super) async fn create_zero_byte_tus(
    ctx: &DavContext,
    parent_id: &str,
    meta: &DavTusMetadata,
    origin: &ExternalOrigin,
    guard: DavWriteGuard<'_>,
) -> Response {
    let outcome = match ctx
        .org_app()
        .put_dav_empty_resource(DavEmptyResource {
            parent_id,
            name: meta.filename.as_str(),
            content_type: &meta.content_type,
            actor_id: &ctx.verified.user_id,
            mtime: meta.client_mtime,
            guard,
        })
        .await
    {
        Ok(out) => out,
        Err(err) => return ctx.write_failed(err),
    };
    let location = origin.url_for(&format!("/dav/_tus/{}", new_id()));
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(0_i64));
    if let Ok(loc) = header_value(&location) {
        headers.insert(LOCATION, loc);
    }
    if let Ok(etag) = EntityTag::strong(&outcome.node.etag)
        && let Ok(val) = header_value(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    (StatusCode::CREATED, headers, Body::empty()).into_response()
}

pub(super) async fn create_non_empty_tus(
    ctx: &DavContext,
    parent_id: &str,
    upload_len: u64,
    meta: DavTusMetadata,
    req_headers: &HeaderMap,
    body: Body,
    origin: &ExternalOrigin,
) -> Response {
    let declared = optional_content_length(req_headers);
    let is_inline = is_offset_octet_stream(req_headers) && declared != Some(0);
    let checksum = if is_inline {
        match parse_optional_checksum(req_headers) {
            Ok(c) => c,
            Err(err) => return err.into_response(),
        }
    } else {
        None
    };
    if is_inline && declared.is_some_and(|len| len > upload_len) {
        discard(body.into_data_stream(), 0).await;
        return AppError::too_large(
            "inline creation-with-upload body exceeds Upload-Length",
            upload_len,
        )
        .into_response();
    }

    let app = ctx.org_app().clone();
    let job = CreateDavTusJob {
        app: app.clone(),
        user_id: ctx.verified.user_id.clone(),
        dav_root_id: ctx.root_access.root.id.clone(),
        req: TusCreateRequest {
            purpose: UploadPurpose::Dav,
            container_id: parent_id.to_owned(),
            workspace_id: ctx.verified.workspace_id.clone().unwrap_or_default(),
            filename: meta.filename,
            size: upload_len,
            content_type: meta.content_type,
        },
        client_mtime: meta.client_mtime,
        origin: origin.clone(),
        inline: is_inline.then_some(InlinePatch {
            declared,
            checksum,
            body,
        }),
    };

    // WebDAV routes are not wrapped in `run_to_completion`, so run creation, optional inline
    // PATCH, and error/disconnect compensation inside a tracked task. Dropping this handler
    // future before `Location` is received cancels `cancelled` and leaves `ack_tx` unsent,
    // causing the tracked task to settle and terminate the upload cleanly.
    let cancelled = CancellationToken::new();
    let cancel_guard = cancelled.clone().drop_guard();
    let (done_tx, done_rx) = oneshot::channel::<Response>();
    let (ack_tx, ack_rx) = oneshot::channel::<()>();

    app.spawn_tracked(run_create_non_empty_tus(job, cancelled, done_tx, ack_rx));

    match done_rx.await {
        Ok(response) => {
            // Confirm response handoff so the tracked task disarms disconnect compensation.
            if ack_tx.send(()).is_err() {
                tracing::debug!("WebDAV TUS creation task exited before delivery ack");
            }
            cancel_guard.disarm();
            response
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

struct InlinePatch {
    declared: Option<u64>,
    checksum: Option<Sha256Digest>,
    body: Body,
}

struct CreateDavTusJob {
    app: App,
    user_id: String,
    dav_root_id: String,
    req: TusCreateRequest,
    client_mtime: Option<i64>,
    origin: ExternalOrigin,
    inline: Option<InlinePatch>,
}

async fn run_create_non_empty_tus(
    job: CreateDavTusJob,
    cancelled: CancellationToken,
    done_tx: oneshot::Sender<Response>,
    ack_rx: oneshot::Receiver<()>,
) {
    let upload = match job
        .app
        .create_dav_tus_upload(&job.user_id, job.req, job.client_mtime)
        .await
    {
        Ok(u) => u,
        Err(err) => {
            if done_tx.send(err.into_response()).is_err() {
                tracing::debug!("WebDAV TUS caller dropped before receiving create error");
            }
            return;
        }
    };

    if cancelled.is_cancelled() {
        terminate_dav_tus(&job.app, &upload.id, &job.user_id).await;
        return;
    }

    let (mut final_offset, mut final_expires, mut completed_etag) =
        (0_i64, upload.expires_at, None);

    if let Some(inline) = job.inline {
        let stream = inline.body.into_data_stream();
        let at = TusPatchAt {
            upload_id: &upload.id,
            user_id: &job.user_id,
            dav_root: Some(&job.dav_root_id),
        };
        let patch_result = tokio::select! {
            biased;
            () = cancelled.cancelled() => {
                terminate_dav_tus(&job.app, &upload.id, &job.user_id).await;
                return;
            }
            result = job.app.patch_tus_upload_at(at, 0, inline.declared, inline.checksum, stream) => result,
        };
        match patch_result {
            Ok(outcome) => {
                final_offset = outcome.offset;
                final_expires = outcome.expires_at;
                completed_etag = outcome.completed_dav_etag;
            }
            Err(err) => {
                terminate_dav_tus(&job.app, &upload.id, &job.user_id).await;
                if done_tx.send(err.into_response()).is_err() {
                    tracing::debug!(
                        upload_id = upload.id,
                        "WebDAV TUS caller dropped before receiving inline PATCH error"
                    );
                }
                return;
            }
        }
    }

    let response = build_created_response(
        &job.origin,
        &upload.id,
        final_offset,
        final_expires,
        completed_etag.as_deref(),
    );
    let delivered = done_tx.send(response).is_ok() && ack_rx.await.is_ok();
    if !delivered && completed_etag.is_none() {
        terminate_dav_tus(&job.app, &upload.id, &job.user_id).await;
    }
}

fn build_created_response(
    origin: &ExternalOrigin,
    upload_id: &str,
    final_offset: i64,
    final_expires: i64,
    completed_etag: Option<&str>,
) -> Response {
    let location = origin.url_for(&format!("/dav/_tus/{upload_id}"));
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(final_offset));
    if let Ok(exp) = http_date_header(final_expires) {
        headers.insert(HDR_UPLOAD_EXPIRES, exp);
    }
    if let Ok(loc) = header_value(&location) {
        headers.insert(LOCATION, loc);
    }
    if let Some(etag_raw) = completed_etag
        && let Ok(etag) = EntityTag::strong(etag_raw)
        && let Ok(val) = header_value(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    (StatusCode::CREATED, headers, Body::empty()).into_response()
}

async fn terminate_dav_tus(app: &App, upload_id: &str, user_id: &str) {
    if let Err(term_err) = app.terminate_tus_upload(upload_id, user_id).await
        && term_err.status() != 404
    {
        tracing::warn!(
            %term_err,
            upload_id,
            "failed to terminate WebDAV TUS upload during creation-with-upload compensation"
        );
    }
}
