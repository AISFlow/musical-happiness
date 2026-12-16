//! WebDAV HTTP server mounted at `/dav` (RFC 4918 Class 1, 2, 3 + RFC 4331 quota +
//! RFC 5689 extended `MKCOL`).
//!
//! Authenticates exclusively via HTTP Basic (device token `fvoci_dav_…` in the password
//! slot); browser session cookies are never accepted here.

mod if_guard;
mod locks;
mod mutate;
mod options;
mod origin;
mod propfind;
mod proppatch;
mod read_write;
mod tus;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt as _;
use fvoci_model::dav::{DavNode, DavNodeKind, DavRefusal, DavTokenAccess, DavTokenScope};
use fvoci_webdav::{
    BodyError, HeaderError, Href, MAX_BODY_BYTES, Method, MethodAccess, PathMode, Precondition,
    Status,
};

use self::origin::{
    DavRoute, RouteParseError, ancestor_href_map_for_prefix, base_path_of, href_for_prefix,
    parse_dav_route,
};
use crate::app::App;
use crate::app::dav::{DavRootAccess, DavWriteError, ResolvedDavNode, VerifiedDavToken};
use crate::client_address::ClientAddress;
use crate::error::{AppError, Reason};
use crate::request_log::Peer;

/// Route prefix where the WebDAV engine is mounted.
pub(crate) const PREFIX: &str = "/dav";

/// RFC 7617 Basic auth challenge returned on missing/invalid `/dav/**` credentials.
const BASIC_CHALLENGE: &str = r#"Basic realm="FVOCI WebDAV", charset="UTF-8""#;

/// Router mounted at [`PREFIX`] (`/dav`), outside `/api/v1` (no JSON/CSRF middleware).
pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/", any(handle_dav))
        .route("/{*path}", any(handle_dav))
        .layer(DefaultBodyLimit::disable())
}

/// Per-request authenticated WebDAV namespace context.
#[derive(Debug, Clone)]
pub(super) struct DavContext {
    pub(super) root_app: App,
    pub(super) verified: VerifiedDavToken,
    pub(super) root_access: DavRootAccess,
    pub(super) base_path: String,
    pub(super) namespace_prefix: Vec<String>,
    pub(super) segments: Vec<String>,
    pub(super) peer: Option<Peer>,
}

/// Boxed HTTP refusal so internal `Result<T, DavReject>` stays pointer-sized.
pub(super) struct DavReject(Box<Response>);

impl DavReject {
    pub(super) fn into_response(self) -> Response {
        *self.0
    }
}

pub(super) fn reject(resp: Response) -> DavReject {
    DavReject(Box::new(resp))
}

impl DavContext {
    pub(super) fn org_app(&self) -> &App {
        &self.verified.app
    }

    pub(super) async fn resolve_target(&self) -> Result<ResolvedDavNode, DavReject> {
        self.org_app()
            .resolve_dav_path(&self.root_access.root, &self.segments)
            .await
            .map_err(|err| reject(err.into_response()))
    }

    /// The answer to a write that did not happen. A refusal of the write's own
    /// transaction names the request's URL: the lock that refused it was taken after the
    /// request's checks, and the request knows none of its nodes.
    pub(super) fn write_failed(&self, error: DavWriteError) -> Response {
        match error {
            DavWriteError::Failed(error) => error.into_response(),
            DavWriteError::Refused(DavRefusal::PreconditionFailed) => {
                StatusCode::PRECONDITION_FAILED.into_response()
            }
            DavWriteError::Refused(DavRefusal::Locked { .. }) => {
                match href_for_node(self, &self.segments, DavNodeKind::Resource) {
                    Ok(href) => dav_precondition_response(
                        StatusCode::LOCKED,
                        &Precondition::LockTokenSubmitted(href),
                    ),
                    Err(resp) => resp.into_response(),
                }
            }
        }
    }
}

async fn handle_dav(State(app): State<App>, request: Request) -> Response {
    let raw_method = request.method().as_str().to_owned();
    let peer = Peer::of(&request);
    let client_ip = request
        .extensions()
        .get::<ClientAddress>()
        .and_then(|ClientAddress(ip)| *ip);
    let (parts, body) = request.into_parts();

    let effective_method = resolve_effective_method(&raw_method, &parts.headers);
    let dav_method: Option<Method> = effective_method.parse().ok();

    let verified = match authenticate_dav_basic(&app, &parts.headers, client_ip).await {
        Ok(v) => v,
        Err(resp) => return resp.into_response(),
    };

    let path_kind = DavPathKind::from_uri_path(parts.uri.path());
    if let Err(refused) = enforce_dav_access(verified.access, dav_method, path_kind) {
        return refused.into_response();
    }

    let is_tus_method = matches!(effective_method.as_str(), "POST" | "PATCH");
    if dav_method.is_none() && !is_tus_method {
        return method_not_allowed_response();
    }

    let base_path = base_path_of(&app.config().server_url);
    let route = match parse_request_route(&parts.uri, dav_method) {
        Ok(route) => route,
        Err(refused) => return refused.into_response(),
    };

    let (root_access, namespace_prefix, segments) = match route {
        DavRoute::ServiceRoot => {
            if dav_method == Some(Method::Options) {
                verified.app.note_dav_activity(verified.org_kind).await;
                return options::handle_options(
                    &verified.app,
                    verified.access,
                    options::OptionsTarget::Dav,
                )
                .await;
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        DavRoute::Tus(upload_id) => {
            verified.app.note_dav_activity(verified.org_kind).await;
            if dav_method == Some(Method::Options) {
                return options::handle_options(
                    &verified.app,
                    verified.access,
                    options::OptionsTarget::Tus,
                )
                .await;
            }
            return tus::handle_tus_endpoint(
                &verified,
                &upload_id,
                &effective_method,
                &parts.headers,
                body,
            )
            .await;
        }
        DavRoute::Personal(segs) => match app.resolve_personal_dav_root(&verified).await {
            Ok(access) => (access, vec!["dav".to_owned(), "personal".to_owned()], segs),
            Err(err) => return err.into_response(),
        },
        DavRoute::Workspace {
            workspace_id,
            segments,
        } => match app
            .resolve_workspace_dav_root(&verified, &workspace_id)
            .await
        {
            Ok(access) => (
                access,
                vec!["dav".to_owned(), "w".to_owned(), workspace_id],
                segments,
            ),
            Err(err) => return err.into_response(),
        },
    };

    let ctx = DavContext {
        root_app: app,
        verified,
        root_access,
        base_path,
        namespace_prefix,
        segments,
        peer,
    };
    ctx.org_app().note_dav_activity(ctx.verified.org_kind).await;

    dispatch_dav_method(&ctx, dav_method, &effective_method, &parts.headers, body).await
}

async fn dispatch_dav_method(
    ctx: &DavContext,
    dav_method: Option<Method>,
    effective_method: &str,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    match dav_method {
        Some(Method::Options) => {
            options::handle_options(
                ctx.org_app(),
                ctx.verified.access,
                options::OptionsTarget::Dav,
            )
            .await
        }
        Some(Method::Propfind) => propfind::handle_propfind(ctx, headers, body).await,
        Some(Method::Proppatch) => proppatch::handle_proppatch(ctx, headers, body).await,
        Some(Method::Get) => {
            read_write::handle_get_or_head(ctx, read_write::ReadKind::Get, headers).await
        }
        Some(Method::Head) => {
            read_write::handle_get_or_head(ctx, read_write::ReadKind::Head, headers).await
        }
        Some(Method::Put) => read_write::handle_put(ctx, headers, body).await,
        Some(Method::Mkcol) => mutate::handle_mkcol(ctx, headers, body).await,
        Some(Method::Delete) => mutate::handle_delete(ctx, headers).await,
        Some(Method::Copy) => {
            mutate::handle_copy_or_move(ctx, mutate::TransferKind::Copy, headers).await
        }
        Some(Method::Move) => {
            mutate::handle_copy_or_move(ctx, mutate::TransferKind::Move, headers).await
        }
        Some(Method::Lock) => locks::handle_lock(ctx, headers, body).await,
        Some(Method::Unlock) => locks::handle_unlock(ctx, headers).await,
        None if effective_method == "POST" => tus::handle_tus_create(ctx, headers, body).await,
        None => method_not_allowed_response(),
    }
}

fn parse_request_route(
    uri: &axum::http::Uri,
    dav_method: Option<Method>,
) -> Result<DavRoute, DavReject> {
    let path_mode = match dav_method {
        Some(Method::Put | Method::Mkcol | Method::Proppatch | Method::Lock) => PathMode::Write,
        _ => PathMode::Lookup,
    };
    if uri.to_string().contains('#') {
        return Err(reject(dav_error_response(
            StatusCode::BAD_REQUEST,
            "request URI must not contain a '#' fragment",
        )));
    }
    // The router hands the path below the server's base path (`FVOCI_BASE_PATH`) and
    // `/dav`; `base_path`, of `server_url`, is the one of the URLs clients see, in hrefs
    // and `Destination` (a proxy in front may strip it before the request comes here).
    let routed = format!("{PREFIX}{}", uri.path());
    parse_dav_route(&routed, "", path_mode).map_err(|err| match err {
        RouteParseError::NotUnderDav => reject(StatusCode::NOT_FOUND.into_response()),
        RouteParseError::BadRequest(msg) => {
            reject(dav_error_response(StatusCode::BAD_REQUEST, &msg))
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DavPathKind {
    Standard,
    Tus,
}

impl DavPathKind {
    fn from_uri_path(path: &str) -> Self {
        if path
            .strip_prefix('/')
            .is_some_and(|rest| rest == "_tus" || rest.starts_with("_tus/"))
        {
            Self::Tus
        } else {
            Self::Standard
        }
    }
}

/// Single choke point enforcing read-only access for `/dav/**` device tokens.
///
/// Read-only tokens may only use methods classified as [`MethodAccess::Read`] (`OPTIONS`,
/// `GET`, `HEAD`, `PROPFIND`), and never TUS upload endpoints (other than `OPTIONS`). Every
/// write method, TUS upload method (including `HEAD` on `/dav/_tus/{id}`), and unknown
/// method is refused with `403` and [`Reason::TokenScopeInsufficient`].
fn enforce_dav_access(
    access: DavTokenAccess,
    dav_method: Option<Method>,
    path_kind: DavPathKind,
) -> Result<(), DavReject> {
    if access.allows_write() {
        return Ok(());
    }
    let allowed = match (path_kind, dav_method) {
        (DavPathKind::Tus, Some(Method::Options)) => true,
        (DavPathKind::Standard, Some(method)) => method.access() == MethodAccess::Read,
        (DavPathKind::Tus, _) | (DavPathKind::Standard, None) => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(reject(
            AppError::forbidden("this WebDAV device token is read-only")
                .with_reason(Reason::TokenScopeInsufficient)
                .into_response(),
        ))
    }
}

fn resolve_effective_method(raw_method: &str, headers: &HeaderMap) -> String {
    if raw_method == "POST"
        && let Some(override_hdr) = headers
            .get("x-http-method-override")
            .and_then(|v| v.to_str().ok())
        && override_hdr.trim().eq_ignore_ascii_case("PATCH")
    {
        return "PATCH".to_owned();
    }
    raw_method.to_owned()
}

/// Authenticates `/dav/**` strictly via HTTP Basic (never reads cookies or Bearer tokens).
async fn authenticate_dav_basic(
    app: &App,
    headers: &HeaderMap,
    client_ip: Option<IpAddr>,
) -> Result<VerifiedDavToken, DavReject> {
    let Some(raw_auth) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return Err(reject(unauthorized_basic()));
    };
    let Some(password) = parse_basic_password(raw_auth) else {
        return Err(reject(unauthorized_basic()));
    };
    match app
        .verify_dav_token(&password, DavTokenScope::Dav, client_ip)
        .await
    {
        Ok(verified) => Ok(verified),
        Err(err) if err.status() == 401 => Err(reject(unauthorized_basic())),
        Err(err) => Err(reject(err.into_response())),
    }
}

fn parse_basic_password(header: &str) -> Option<String> {
    let (scheme, encoded) = header.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = STANDARD.decode(encoded.trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (_, password) = text.split_once(':')?;
    (!password.is_empty()).then(|| password.to_owned())
}

fn unauthorized_basic() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(WWW_AUTHENTICATE, HeaderValue::from_static(BASIC_CHALLENGE))],
        Body::empty(),
    )
        .into_response()
}

/// The WebDAV classes served (`DAV`): 1, 2 with its `LOCK` and `UNLOCK`, and 3.
pub(super) const DAV_CLASSES: &str = "1, 2, 3, extended-mkcol";

/// The WebDAV methods served (`Allow`): every one, `LOCK` and `UNLOCK` among them.
pub(super) fn allowed_methods() -> String {
    Method::ALL
        .into_iter()
        .map(Method::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn method_not_allowed_response() -> Response {
    let allow = allowed_methods();
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&allow) {
        headers.insert(ALLOW, val);
    }
    (StatusCode::METHOD_NOT_ALLOWED, headers, Body::empty()).into_response()
}

pub(super) fn href_for_node(
    ctx: &DavContext,
    rel_segments: &[String],
    kind: DavNodeKind,
) -> Result<Href, DavReject> {
    href_for_prefix(&ctx.base_path, &ctx.namespace_prefix, rel_segments, kind)
}

pub(super) fn ancestor_href_map(
    ctx: &DavContext,
    ancestor_ids: &[String],
    target: Option<(&DavNode, &Href)>,
) -> BTreeMap<String, Href> {
    ancestor_href_map_for_prefix(
        &ctx.base_path,
        &ctx.namespace_prefix,
        &ctx.segments,
        ancestor_ids,
        target,
    )
}

/// Reads an XML WebDAV body bounded to [`MAX_BODY_BYTES`] and `PART_IDLE_TIMEOUT`.
pub(super) async fn read_bounded_xml(body: Body) -> Result<Vec<u8>, DavReject> {
    read_bounded_xml_with_timeout(body, crate::app::PART_IDLE_TIMEOUT).await
}

async fn read_bounded_xml_with_timeout(
    body: Body,
    timeout: Duration,
) -> Result<Vec<u8>, DavReject> {
    let mut out = Vec::new();
    let mut stream = body.into_data_stream();
    loop {
        let chunk = match tokio::time::timeout(timeout, stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(_))) => return Err(reject(StatusCode::BAD_REQUEST.into_response())),
            Ok(None) => return Ok(out),
            Err(_) => return Err(reject(StatusCode::REQUEST_TIMEOUT.into_response())),
        };
        if out.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
            return Err(reject(dav_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "WebDAV XML request body exceeds 128 KiB limit",
            )));
        }
        out.extend_from_slice(&chunk);
    }
}

pub(super) fn dav_status_to_http(status: Status) -> StatusCode {
    StatusCode::from_u16(status.code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

pub(super) fn body_error_response(err: &BodyError) -> Response {
    let code = dav_status_to_http(err.status());
    if let Some(pre) = err.precondition() {
        return dav_precondition_response(code, &pre);
    }
    dav_error_response(code, &err.to_string())
}

pub(super) fn header_error_response(err: &HeaderError) -> Response {
    let code = dav_status_to_http(err.status());
    if let Some(pre) = err.precondition() {
        return dav_precondition_response(code, &pre);
    }
    dav_error_response(code, &err.to_string())
}

pub(super) fn dav_precondition_response(status: StatusCode, pre: &Precondition) -> Response {
    xml_response(status, pre.to_body())
}

pub(super) fn xml_response(status: StatusCode, bytes: Vec<u8>) -> Response {
    let ct = HeaderValue::from_static("application/xml; charset=utf-8");
    (status, [(CONTENT_TYPE, ct)], Body::from(bytes)).into_response()
}

pub(super) fn dav_error_response(status: StatusCode, message: &str) -> Response {
    let ct = HeaderValue::from_static("text/plain; charset=utf-8");
    (status, [(CONTENT_TYPE, ct)], Body::from(message.to_owned())).into_response()
}

#[cfg(test)]
mod tests;
