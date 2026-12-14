//! A board's or a wiki's site (`/s/{slug}`): its settings, for the container's admins;
//! what anybody reads of it without signing in, under `/public/sites/{slug}`; and its
//! copy into a workspace of a signed-in reader's own.
//!
//! The reads look at nothing of the request but the address, the page or the file, and
//! the client's address: a session that comes along is not read. An address that opens
//! no site, a site taken down, a site of an organization whose public links are off, and
//! one whose container is in the trash answer alike, 404; each such answer counts
//! against the client's address as a public link's does (`App::shared_reads`). What
//! they answer is no page of the site: search engines are told not to index it
//! (`X-Robots-Tag`), and a file only where the site lets them index its pages.

use axum::body::Bytes;
use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{Extension, FromRequestParts, Path, RawPathParams, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method};
use axum::response::Response;
use fvoci_model::{
    ContainerKinds, CopiedContainerResult, OrgKind, Page, PublicSite, PublicSiteHit,
    PublicSiteShell,
};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::bodies::Binary;
use super::contract::params::{
    AcceptLanguage, DeviceTimeZone, FileId, MemberWorkspaceId, PublishedContainerId, SitePageId,
    SiteSearchLimit, SiteSearchText, SiteSlug,
};
use super::contract::tag;
use super::files::{FileRequest, serve_container_file};
use super::query::QueryParams;
use super::workspace::{InShared, InWorkspace};
use super::{
    ApiResult, RequiredSession, created, decode_object, device, json_response, no_content,
    require_container_permission,
};
use crate::app::{App, FILE, OpenedSite, SITE_SEARCH_MAX_CHARS, SITE_SEARCH_MAX_HITS, SiteClone};
use crate::client_address::ClientAddress;
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// The path parameter that names the site.
const SLUG: &str = "slug";

/// How many hits a search of a site answers with unless it asks for fewer.
const DEFAULT_HITS: i64 = 20;

/// The header that tells search engines whether to index what it comes with.
const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// `response`, which search engines are told not to index nor follow.
fn not_indexed(mut response: Response) -> Response {
    let value = HeaderValue::from_static("noindex, nofollow");
    response.headers_mut().insert(X_ROBOTS_TAG, value);
    response
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_settings,
            handle_set_settings,
            handle_delete_settings
        ))
        .routes(routes!(handle_clone_site))
}

pub(super) fn public_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_site))
        .routes(routes!(handle_get_site_page))
        .routes(routes!(handle_get_site_file))
        .routes(routes!(handle_search_site))
}

/// A board or a wiki as the admins of its site reach it: the application of the
/// workspace narrowed to boards and wikis, where the user may share the container. A
/// diary, a course or a trip is not there, as an identifier of nothing is not.
async fn managed(ws: InWorkspace, container_id: &str) -> Result<(App, OrgKind), AppError> {
    let app = ws.app.reaching(ContainerKinds::PUBLISHED);
    require_container_permission(
        &app,
        &ws.caller.user_id,
        container_id,
        ContainerPermission::Share,
        "access denied to publishing the board",
    )
    .await?;
    app.container(container_id).await?;
    Ok((app, ws.kind))
}

/// The site of a board or a wiki
///
/// The settings of the container's site: its address, whether it is enabled, its title
/// and description, and what it lets readers do. A container that was never published
/// is not enabled and has no address (`slug` is empty); so is one that went to the trash
/// and came back, as the trash takes the site with it and frees its address. For the
/// container's admins; a diary, a course or a trip is 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/public-site",
    operation_id = "getPublicSiteSettings",
    tag = tag::PUBLIC_LINKS,
    params(MemberWorkspaceId, PublishedContainerId),
    responses((status = 200, description = "The site's settings.", body = PublicSite)),
)]
async fn handle_get_settings(
    InShared(ws): InShared,
    Path((_, container_id)): Path<(String, String)>,
) -> ApiResult {
    let (app, _) = managed(ws, &container_id).await?;
    Ok(json_response(&app.public_site(&container_id).await?))
}

/// Publish a board or a wiki as a site, or change its site
///
/// Keeps the settings of the container's site, whole: `slug` is its address, 4 to 64
/// small ASCII letters, digits and hyphens, not at its ends, one over the server, and not
/// one the server keeps for itself (`api`, `shared`, `static` and such); `siteTitle` (at
/// most 120 characters; empty for the container's title) and `siteDescription` (at most
/// 300) are what the site and link previews show. `enabled` publishes it at
/// `/s/{slug}`; `allowSearch` lets readers search it (on unless sent `false`);
/// `allowTemplateClone` lets a signed-in reader copy it into a workspace of their own
/// (`clonePublicSite`); `allowIndexing` lets search engines index it, which it is not
/// (`noindex`) otherwise. 409 with the reason `slug_taken` for an address another site
/// has. Where the server is configured without public links every request is 403
/// (`sharing_disabled`); while the organization has its public links off, enabling a
/// site is 403 (`public_links_off`). A board or a wiki of the user's own space is not
/// published (403 `personal_space_not_publishable`). For the container's admins; a diary, a course or a trip is 404.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/containers/{containerId}/public-site",
    operation_id = "setPublicSiteSettings",
    tag = tag::PUBLIC_LINKS,
    params(MemberWorkspaceId, PublishedContainerId),
    request_body = PublicSite,
    responses((status = 200, description = "The site's settings as stored.", body = PublicSite)),
)]
async fn handle_set_settings(
    InShared(ws): InShared,
    Path((_, container_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let user_id = ws.caller.user_id.clone();
    let (app, kind) = managed(ws, &container_id).await?;
    if !app.config().allow_public_links {
        return Err(
            AppError::forbidden("public sharing is turned off on this server")
                .with_reason(Reason::SharingDisabled),
        );
    }
    if kind == OrgKind::Personal {
        return Err(AppError::forbidden(
            "the boards and wikis of your own space are not published",
        )
        .with_reason(Reason::PersonalSpaceNotPublishable));
    }
    let mut site: PublicSite = decode_object(&body)?;
    site.container_id = container_id;
    let site = app.put_public_site(site, &user_id).await?;
    tracing::debug!(
        container_id = site.container_id,
        enabled = site.enabled,
        "PUT public-site"
    );
    Ok(json_response(&site))
}

/// Take a board's or a wiki's site down
///
/// Takes the container's site down and forgets its settings and address, which another
/// site may take then. A container without a site is left as it is (204 too). For the
/// container's admins; a diary, a course or a trip is 404.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/containers/{containerId}/public-site",
    operation_id = "deletePublicSiteSettings",
    tag = tag::PUBLIC_LINKS,
    params(MemberWorkspaceId, PublishedContainerId),
    responses((status = 204, description = "The site is down.")),
)]
async fn handle_delete_settings(
    InShared(ws): InShared,
    Path((_, container_id)): Path<(String, String)>,
) -> ApiResult {
    let (app, _) = managed(ws, &container_id).await?;
    app.delete_public_site(&container_id).await?;
    Ok(no_content())
}

/// The site an address under `/public/sites/{slug}` opens, without a session.
///
/// Extraction fails with 404 unless the address opens a site, and with 429 for a
/// client address that has had too many such answers of late.
#[derive(Debug)]
pub(crate) struct InPublicSite(OpenedSite);

impl FromRequestParts<App> for InPublicSite {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let address = parts
            .extensions
            .get::<ClientAddress>()
            .and_then(|address| address.0);
        app.shared_reads().admit(address)?;
        let slug = match RawPathParams::from_request_parts(parts, app).await {
            Ok(params) => params
                .iter()
                .find(|(name, _)| *name == SLUG)
                .map(|(_, value)| value.to_owned())
                .ok_or_else(|| AppError::internal("the route names no site"))?,
            // A path that is no text names no site.
            Err(RawPathParamsRejection::InvalidUtf8InPathParam(_)) => String::new(),
            Err(_) => return Err(AppError::internal("the route has no path parameters")),
        };
        let Some(site) = app.enter_public_site(&slug).await? else {
            app.shared_reads().failed(address);
            return Err(AppError::not_found("site"));
        };
        Ok(Self(site))
    }
}

/// A published site
///
/// The site at `/s/{slug}` as anybody reads it, without a session: its title (its own,
/// or else its container's), description and icon, whether it is a wiki's or a board's,
/// what it lets readers do, and a wiki's pages without their bodies or a board's
/// properties, views and first 500 cards without their bodies (`cardsComplete` says
/// whether that is all). Nothing names a user: makers, writers and the people of cards
/// and of views' filters are empty. `allowTemplateClone` is `true` only where the
/// organization lets what is in it be copied out. 404 for an address that opens no
/// enabled site, of an organization in use whose public links are on; 429 for a client
/// address that has had many such answers within a minute.
#[utoipa::path(
    get,
    path = "/public/sites/{slug}",
    operation_id = "getPublicSite",
    tag = tag::PUBLIC_LINKS,
    params(SiteSlug),
    security(()),
    responses((status = 200, description = "The site.", body = PublicSiteShell)),
)]
async fn handle_get_site(InPublicSite(site): InPublicSite) -> ApiResult {
    Ok(not_indexed(json_response(&site.shell().await?)))
}

/// A page of a published site
///
/// A page of the site's wiki, or a card of the site's board, with its body, read as
/// `getPublicSite` is. Nothing names a user: `createdBy` and `modifiedBy` are empty, and
/// so is the `userId` of every mention in its body. A reference in the body keeps its
/// `id` if it names a page or a card of the site, and has an empty one for anything
/// else. Its comments and its versions are not read. Anything but a live page or card of
/// the site is 404.
#[utoipa::path(
    get,
    path = "/public/sites/{slug}/pages/{pageId}",
    operation_id = "getPublicSitePage",
    tag = tag::PUBLIC_LINKS,
    params(SiteSlug, SitePageId),
    security(()),
    responses((status = 200, description = "The page or the card.", body = Page)),
)]
async fn handle_get_site_page(
    InPublicSite(site): InPublicSite,
    Path((_, page_id)): Path<(String, String)>,
) -> ApiResult {
    Ok(not_indexed(json_response(&site.page(&page_id).await?)))
}

/// A file of a published site
///
/// What `getFile` gives of a file the site shows, read as `getPublicSite` is: an image
/// or a file of the body of one of its pages or cards. A file of another container, and
/// one that only an attachment, a comment or a card template has, is not there (404).
/// Search engines are told not to index it (`X-Robots-Tag`) unless the site lets them
/// index its pages.
#[utoipa::path(
    get,
    path = "/public/sites/{slug}/files/{fileId}",
    operation_id = "getPublicSiteFile",
    tag = tag::PUBLIC_LINKS,
    params(SiteSlug, FileId),
    security(()),
    responses(
        (status = 200, description = "The file.", body = inline(Binary), content_type = "application/octet-stream"),
        (status = 206, description = "The range of the file that was asked for, as `getFile` answers it.", body = inline(Binary), content_type = "application/octet-stream"),
    ),
)]
async fn handle_get_site_file(
    InPublicSite(site): InPublicSite,
    Path((_, file_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> ApiResult {
    // A file the site does not show is as missing as one that does not exist.
    if !site.shows_file(&file_id).await? {
        return Err(AppError::not_found(FILE));
    }
    let asked = FileRequest {
        method: &method,
        headers: &headers,
    };
    let served = serve_container_file(&site.app, site.container_id(), &file_id, asked).await?;
    Ok(if site.site.allow_indexing {
        served
    } else {
        not_indexed(served)
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct SiteSearchQuery {
    q: String,
    limit: String,
}

/// Search a published site
///
/// The pages of the site's wiki, or the cards of its board, whose title or text holds
/// every word of `q` (the first 8), in any letter case: of that one container and
/// nothing else. Those whose title holds every word first, then the most recently
/// changed; each with a piece of its text around the first word. 404 where the site does
/// not let readers search it (`allowSearch`), as for an address that opens nothing; 400
/// for a `q` longer than 200 characters or a `limit` outside 1 to 30; 429 for a client
/// address that searches more often than a user may (`Retry-After` says how long to
/// wait); 503 with the reason `search_unavailable`, as for a member's search, while the
/// searches of sites or of the database are busy, or for one that took too long.
#[utoipa::path(
    get,
    path = "/public/sites/{slug}/search",
    operation_id = "searchPublicSite",
    tag = tag::PUBLIC_LINKS,
    params(SiteSlug, SiteSearchText, SiteSearchLimit),
    security(()),
    responses((status = 200, description = "The hits, the best first.", body = Vec<PublicSiteHit>)),
)]
async fn handle_search_site(
    InPublicSite(site): InPublicSite,
    client: Option<Extension<ClientAddress>>,
    QueryParams(query): QueryParams<SiteSearchQuery>,
) -> ApiResult {
    if !site.site.allow_search {
        return Err(AppError::not_found("site"));
    }
    let address = client.and_then(|Extension(address)| address.0);
    site.app.search().sites().admit(address)?;
    let most = SITE_SEARCH_MAX_CHARS;
    if query.q.chars().count() > most {
        return Err(AppError::bad_request(format_args!(
            "invalid `q` parameter: above {most} characters"
        ))
        .with_parameter("q")
        .with_limit(u64::try_from(most).unwrap_or(u64::MAX)));
    }
    let limit = match query.limit.as_str() {
        "" => DEFAULT_HITS,
        text => text
            .parse::<i64>()
            .ok()
            .filter(|limit| (1..=SITE_SEARCH_MAX_HITS).contains(limit))
            .ok_or_else(|| {
                AppError::bad_request("invalid `limit` parameter: a whole number from 1 to 30")
                    .with_parameter("limit")
            })?,
    };
    Ok(not_indexed(json_response(
        &site.search(&query.q, limit).await?,
    )))
}

/// What `clonePublicSite` takes.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PublicSiteCloneRequest {
    /// The workspace the copy is made in: one the user works in, not as a guest.
    workspace_id: String,
    /// The copy's title; left out or blank for the site's container's, with `copy`.
    #[serde(default)]
    title: Option<String>,
}

/// Copy a published site into a workspace of your own
///
/// Copies the site's wiki (its pages, their tree and bodies) or board (its properties,
/// views and cards) with the files their bodies show, as the site shows them, into
/// `workspaceId`, where the user becomes the copy's admin: a template, holding nothing
/// of the people it came from. Attachments, comments, versions, reactions and members
/// are not copied; makers and writers become the user; mentions become plain text; the values
/// of person properties and the people of views' filters are emptied; a reference to
/// anything outside the copy becomes plain text. The copy is held to the target
/// organization's limits (pages, and storage: 507 with the reason `storage_full`). 404
/// for an address that opens no site, or a site that is not to be copied
/// (`allowTemplateClone`, or its organization's `allowCopyOut`), which counts against
/// the client's address as a read of it does (429 after many); 400 without
/// `workspaceId`, whatever the address; 404 for a workspace the user does not work in,
/// or only as a guest.
#[utoipa::path(
    post,
    path = "/public/sites/{slug}/clone",
    operation_id = "clonePublicSite",
    tag = tag::PUBLIC_LINKS,
    params(SiteSlug, AcceptLanguage, DeviceTimeZone),
    request_body = PublicSiteCloneRequest,
    responses(
        (status = 201, description = "The copy, and how many of the site's files it lacks.", body = CopiedContainerResult),
    ),
)]
async fn handle_clone_site(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(slug): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let request: PublicSiteCloneRequest = decode_object(&body)?;
    let clone = SiteClone {
        slug: &slug,
        workspace_id: &request.workspace_id,
        title: request.title.as_deref(),
        address: client.and_then(|Extension(address)| address.0),
    };
    let copied = app
        .clone_public_site(&session, clone, &device(&headers))
        .await?;
    Ok(created(&copied))
}
