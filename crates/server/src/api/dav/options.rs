//! WebDAV and TUS `OPTIONS` discovery (`DAV`, `MS-Author-Via`, `Allow`, and `Tus-*`
//! headers), derived from the target route family and the token's access mode.

use axum::body::Body;
use axum::http::header::ALLOW;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavTokenAccess;
use fvoci_webdav::{Method, MethodAccess};

use super::{DAV_CLASSES, allowed_methods};
use crate::api::uploads::headers::{
    HDR_TUS_CHECKSUM_ALGO, HDR_TUS_EXTENSION, HDR_TUS_MAX_SIZE, HDR_TUS_RESUMABLE, HDR_TUS_VERSION,
};
use crate::app::{App, TUS_CHECKSUM_ALGORITHM, TUS_EXTENSIONS, TUS_RESUMABLE};

/// Which WebDAV route family an `OPTIONS` discovery request targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OptionsTarget {
    /// Standard WebDAV service root, personal space, or workspace path.
    Dav,
    /// Two-way WebDAV Markdown Vault (`/dav/vault/**`).
    Vault,
    /// TUS resumable upload URL (`/dav/_tus/{upload_id}`).
    Tus,
}

/// Answers `OPTIONS` on `/dav`, any valid root, any existing/unmapped path beneath a valid
/// root, or a TUS upload URL (Zotero `10.0.10` sends `OPTIONS` before `MKCOL`; `rclone`
/// inspects `Tus-*` headers on `OPTIONS` for oCIS resumable upload discovery).
pub(super) async fn handle_options(
    org_app: &App,
    access: DavTokenAccess,
    target: OptionsTarget,
) -> Response {
    let mut headers = HeaderMap::new();
    let dav_classes = match target {
        OptionsTarget::Vault => "1, 2",
        OptionsTarget::Dav | OptionsTarget::Tus => DAV_CLASSES,
    };
    headers.insert("dav", HeaderValue::from_static(dav_classes));
    headers.insert("ms-author-via", HeaderValue::from_static("DAV"));
    if access.allows_write() && target != OptionsTarget::Vault {
        headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
        headers.insert(HDR_TUS_VERSION, HeaderValue::from_static(TUS_RESUMABLE));
        headers.insert(HDR_TUS_EXTENSION, HeaderValue::from_static(TUS_EXTENSIONS));
        headers.insert(
            HDR_TUS_CHECKSUM_ALGO,
            HeaderValue::from_static(TUS_CHECKSUM_ALGORITHM),
        );
        if let Ok(limits) = org_app.file_limits().await {
            headers.insert(HDR_TUS_MAX_SIZE, HeaderValue::from(limits.largest_file));
        }
    }
    let allow = match (target, access.allows_write()) {
        // TUS creates with `POST` and appends with `PATCH`.
        (OptionsTarget::Dav, true) => format!("{}, POST, PATCH", allowed_methods()),
        (OptionsTarget::Vault, true) => allowed_methods(),
        (OptionsTarget::Dav | OptionsTarget::Vault, false) => Method::ALL
            .into_iter()
            .filter(|m| m.access() == MethodAccess::Read)
            .map(Method::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        (OptionsTarget::Tus, true) => "OPTIONS, HEAD, PATCH, DELETE".to_owned(),
        (OptionsTarget::Tus, false) => "OPTIONS".to_owned(),
    };
    if let Ok(val) = HeaderValue::from_str(&allow) {
        headers.insert(ALLOW, val);
    }
    (StatusCode::OK, headers, Body::empty()).into_response()
}

/// Dispatches non-file-drive WebDAV routes (`ServiceRoot`, `Tus`, and `Vault*`).
pub(super) async fn handle_non_drive(
    (app, verified, route): (
        App,
        crate::app::dav::VerifiedDavToken,
        super::origin::DavRoute,
    ),
    (dav_method, effective_method, base_path, peer): (
        Option<Method>,
        &str,
        String,
        Option<crate::request_log::Peer>,
    ),
    (headers, body): (HeaderMap, Body),
) -> Response {
    match route {
        super::origin::DavRoute::ServiceRoot if dav_method == Some(Method::Options) => {
            verified.app.note_dav_activity(verified.org_kind).await;
            handle_options(&verified.app, verified.access, OptionsTarget::Dav).await
        }
        super::origin::DavRoute::ServiceRoot => StatusCode::NOT_FOUND.into_response(),
        super::origin::DavRoute::Tus(_) if dav_method == Some(Method::Options) => {
            verified.app.note_dav_activity(verified.org_kind).await;
            handle_options(&verified.app, verified.access, OptionsTarget::Tus).await
        }
        super::origin::DavRoute::Tus(upload_id) => {
            verified.app.note_dav_activity(verified.org_kind).await;
            super::tus::handle_tus_endpoint(&verified, &upload_id, effective_method, &headers, body)
                .await
        }
        vault_route => {
            Box::pin(super::vault::handle_vault(
                (app, verified, vault_route),
                (dav_method, base_path, peer),
                (headers, body),
            ))
            .await
        }
    }
}
