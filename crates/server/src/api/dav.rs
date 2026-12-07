//! WebDAV HTTP server mounted at `/dav` (RFC 4918 Class 1, 2, 3 + RFC 4331 quota +
//! RFC 5689 extended `MKCOL`).
//!
//! Authenticates exclusively via HTTP Basic (device token `fvoci_dav_…` in the password
//! slot); browser session cookies are never accepted here.

mod if_guard;
mod locks;
mod mutate;
mod origin;
mod propfind;
mod proppatch;
mod read_write;

use std::collections::BTreeMap;
use std::net::IpAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, OriginalUri, Request, State};
use axum::http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt as _;
use fvoci_model::dav::{DavNode, DavNodeKind, DavTokenScope};
use fvoci_webdav::{
    BodyError, HeaderError, Href, MAX_BODY_BYTES, Method, PathMode, Precondition, Status,
};

use self::origin::{DavRoute, RouteParseError, base_path_of, parse_dav_route};
use crate::app::App;
use crate::app::dav::{DavRootAccess, ResolvedDavNode, VerifiedDavToken};
use crate::client_address::ClientAddress;
use crate::request_log::Peer;

/// Route prefix where the WebDAV engine is mounted.
pub(crate) const PREFIX: &str = "/dav";

/// RFC 7617 Basic auth challenge returned on missing/invalid `/dav/**` credentials.
const BASIC_CHALLENGE: &str = r#"Basic realm="fvoci WebDAV", charset="UTF-8""#;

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
}

async fn handle_dav(
    State(app): State<App>,
    OriginalUri(orig_uri): OriginalUri,
    request: Request,
) -> Response {
    let method_str = request.method().as_str().to_owned();
    let dav_method: Method = match method_str.parse() {
        Ok(m) => m,
        Err(_) => return method_not_allowed_response(),
    };
    let peer = Peer::of(&request);
    let client_ip = request
        .extensions()
        .get::<ClientAddress>()
        .and_then(|ClientAddress(ip)| *ip);
    let (parts, body) = request.into_parts();

    let verified = match authenticate_dav_basic(&app, &parts.headers, client_ip).await {
        Ok(v) => v,
        Err(resp) => return resp.into_response(),
    };

    let base_path = base_path_of(&app.config().server_url);
    let path_mode = match dav_method {
        Method::Put | Method::Mkcol | Method::Proppatch | Method::Lock => PathMode::Write,
        _ => PathMode::Lookup,
    };
    let route = match parse_dav_route(orig_uri.path(), &base_path, path_mode) {
        Ok(r) => r,
        Err(RouteParseError::NotUnderDav) => return StatusCode::NOT_FOUND.into_response(),
        Err(RouteParseError::BadRequest(msg)) => {
            return dav_error_response(StatusCode::BAD_REQUEST, &msg);
        }
    };

    let (root_access, namespace_prefix, segments) = match route {
        DavRoute::ServiceRoot => {
            if dav_method == Method::Options {
                verified.app.note_dav_activity(verified.org_kind).await;
                return propfind::handle_options();
            }
            return StatusCode::NOT_FOUND.into_response();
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
        DavRoute::Tus(_) => return StatusCode::NOT_FOUND.into_response(),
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

    match dav_method {
        Method::Options => propfind::handle_options(),
        Method::Propfind => propfind::handle_propfind(&ctx, &parts.headers, body).await,
        Method::Proppatch => proppatch::handle_proppatch(&ctx, &parts.headers, body).await,
        Method::Get => {
            read_write::handle_get_or_head(&ctx, read_write::ReadKind::Get, &parts.headers).await
        }
        Method::Head => {
            read_write::handle_get_or_head(&ctx, read_write::ReadKind::Head, &parts.headers).await
        }
        Method::Put => read_write::handle_put(&ctx, &parts.headers, body).await,
        Method::Mkcol => mutate::handle_mkcol(&ctx, &parts.headers, body).await,
        Method::Delete => mutate::handle_delete(&ctx, &parts.headers).await,
        Method::Copy => {
            mutate::handle_copy_or_move(&ctx, mutate::TransferKind::Copy, &parts.headers).await
        }
        Method::Move => {
            mutate::handle_copy_or_move(&ctx, mutate::TransferKind::Move, &parts.headers).await
        }
        Method::Lock => locks::handle_lock(&ctx, &parts.headers, body).await,
        Method::Unlock => locks::handle_unlock(&ctx, &parts.headers).await,
    }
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

fn method_not_allowed_response() -> Response {
    let allow = Method::ALL
        .into_iter()
        .map(Method::as_str)
        .collect::<Vec<_>>()
        .join(", ");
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

pub(super) fn href_for_prefix(
    base_path: &str,
    namespace_prefix: &[String],
    rel_segments: &[String],
    kind: DavNodeKind,
) -> Result<Href, DavReject> {
    let mut all: Vec<&str> = Vec::new();
    for seg in base_path.split('/').filter(|s| !s.is_empty()) {
        all.push(seg);
    }
    for seg in namespace_prefix {
        all.push(seg.as_str());
    }
    for seg in rel_segments {
        all.push(seg.as_str());
    }
    let res = match kind {
        DavNodeKind::Collection => Href::collection(all),
        DavNodeKind::Resource => Href::resource(all),
    };
    res.map_err(|_| reject(StatusCode::INTERNAL_SERVER_ERROR.into_response()))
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

pub(super) fn ancestor_href_map_for_prefix(
    base_path: &str,
    namespace_prefix: &[String],
    segments: &[String],
    ancestor_ids: &[String],
    target: Option<(&DavNode, &Href)>,
) -> BTreeMap<String, Href> {
    let mut map = BTreeMap::new();
    for (idx, id) in ancestor_ids.iter().enumerate() {
        let prefix = &segments[..idx.min(segments.len())];
        if let Ok(href) =
            href_for_prefix(base_path, namespace_prefix, prefix, DavNodeKind::Collection)
        {
            map.insert(id.clone(), href);
        }
    }
    if let Some((node, href)) = target {
        map.insert(node.id.clone(), href.clone());
    }
    map
}

/// Reads an XML WebDAV request body bounded strictly to [`MAX_BODY_BYTES`] (128 KiB),
/// answering `413 Payload Too Large` immediately on overflow.
pub(super) async fn read_bounded_xml(body: Body) -> Result<Vec<u8>, DavReject> {
    let mut out = Vec::new();
    let mut stream = body.into_data_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|_| reject(StatusCode::BAD_REQUEST.into_response()))?;
        if out.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
            return Err(reject(dav_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "WebDAV XML request body exceeds 128 KiB limit",
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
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
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    (status, headers, Body::from(bytes)).into_response()
}

pub(super) fn dav_error_response(status: StatusCode, message: &str) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    (status, headers, Body::from(message.to_owned())).into_response()
}
