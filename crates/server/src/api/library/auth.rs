//! Dual-auth workspace extractor for the two Zotero-plugin-callable endpoints
//! (`POST /w/{workspaceId}/library/visibility` and `POST /w/{workspaceId}/cards/{cardId}/citations`).
//!
//! Accepts EITHER a normal browser session ([`InLinked`]) OR `Authorization: Bearer fvoci_dav_...`
//! verified via [`App::verify_dav_token`] with [`DavTokenScope::LibrarySync`], keeping
//! `Delegated` and `TOKEN_OPERATIONS` strictly reserved for personal API tokens (`fvoci_pat_`).

use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use fvoci_model::dav::{DAV_TOKEN_PREFIX, DavTokenScope};
use fvoci_model::paper::PaperScope;
use fvoci_model::{OrgKind, WorkspaceRole, is_id};

use crate::api::query::non_empty_opt;
use crate::api::workspace::{InLinked, InWorkspace};
use crate::app::{App, PaperReader};
use crate::client_address::ClientAddress;
use crate::error::AppError;
use crate::http_credentials::bearer_token;

const WORKSPACE_ID: &str = "workspaceId";

pub(super) fn reader_of(ws: &InWorkspace) -> PaperReader<'_> {
    PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    }
}

pub(super) fn optional_uuid(raw: &str, param: &str) -> Result<Option<String>, AppError> {
    let value = non_empty_opt(raw);
    if let Some(ref id) = value
        && !is_id(id)
    {
        return Err(
            AppError::bad_request(format_args!("{param} must be a UUID")).with_parameter(param),
        );
    }
    Ok(value)
}

pub(super) fn parse_scope(raw: &str) -> Result<PaperScope, AppError> {
    raw.parse::<PaperScope>()
        .map_err(|e| AppError::bad_request(e.to_string()).with_parameter("scope"))
}

/// Authenticated workspace handle obtained from either a browser session or a
/// `library_sync`-scoped `fvoci_dav_` device token.
pub(super) struct LibrarySyncWorkspace {
    pub(super) app: App,
    pub(super) user_id: String,
    pub(super) workspace_id: String,
    pub(super) role: WorkspaceRole,
    pub(super) org_kind: OrgKind,
}

impl LibrarySyncWorkspace {
    pub(super) fn reader(&self) -> PaperReader<'_> {
        PaperReader {
            user_id: &self.user_id,
            workspace_id: &self.workspace_id,
            role: self.role,
            org_kind: self.org_kind,
        }
    }

    pub(super) fn require_no_guest(&self) -> Result<(), AppError> {
        if self.role == WorkspaceRole::Guest {
            return Err(AppError::not_found("workspace"));
        }
        Ok(())
    }
}

impl FromRequestParts<App> for LibrarySyncWorkspace {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        if let Some(raw_token) = bearer_token(&parts.headers)
            && raw_token.starts_with(DAV_TOKEN_PREFIX)
        {
            let client_ip = parts.extensions.get::<ClientAddress>().and_then(|a| a.0);
            let verified = app
                .verify_dav_token(raw_token, DavTokenScope::LibrarySync, client_ip)
                .await?;
            let params = match RawPathParams::from_request_parts(parts, app).await {
                Ok(params) => params,
                Err(RawPathParamsRejection::InvalidUtf8InPathParam(error)) => {
                    return Err(
                        if error.to_string().ends_with(&format!("`{WORKSPACE_ID}`")) {
                            AppError::not_found("workspace")
                        } else {
                            AppError::bad_request("malformed path parameter")
                        },
                    );
                }
                Err(_) => return Err(AppError::internal("the route has no path parameters")),
            };
            let workspace_id = params
                .iter()
                .find(|(name, _)| *name == WORKSPACE_ID)
                .map(|(_, value)| value.to_owned())
                .ok_or_else(|| AppError::internal("the route names no workspace"))?;
            let (scoped_app, role, org_kind) = app
                .enter_workspace_for_dav_token(&verified, &workspace_id)
                .await?;
            return Ok(Self {
                app: scoped_app,
                user_id: verified.user_id,
                workspace_id,
                role,
                org_kind,
            });
        }

        let InLinked(ws) = InLinked::from_request_parts(parts, app).await?;
        Ok(Self {
            app: ws.app,
            user_id: ws.caller.user_id,
            workspace_id: ws.workspace_id,
            role: ws.role,
            org_kind: ws.kind,
        })
    }
}
