//! Office hours: the booking pages a member hosts, under `/w/{workspaceId}/...` with a
//! session, and what whoever holds a page's address reads and books under
//! `/book/{token}`, with none.
//!
//! The routes of an address look at nothing of the request but the token, the body and
//! the client's address, as a form's do. A token that opens no page that offers slots
//! (one turned off, given a new token or deleted, of a board in the trash or that its
//! host may no longer share, or of an organization with its public links off)
//! answers 404 as any other does, and counts against the client's address
//! (`App::shared_reads`); each slot booked counts against it as a card sent through a
//! form does (`App::form_submissions`), and so does each slot asked for and refused.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderMap;
use axum::http::header::ACCEPT_LANGUAGE;
use fvoci_model::scheduling::booking::{
    BookedSlot, BookingClaim, BookingClaimed, BookingPage, BookingPagePatch, BookingPageSettings,
    PublicBookingPage,
};
use fvoci_model::{ContainerKind, OrgKind};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::board_forms::FormAddress;
use super::contract::params::{
    BoardId, BookedSlotId, BookingPageId, BookingToken, MemberWorkspaceId,
};
use super::contract::tag;
use super::workspace::InWorkspace;
use super::{
    ApiResult, created, decode_object, json_response, no_content, require_container_permission,
};
use crate::app::{App, PageOfHost};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_booking_pages))
        .routes(routes!(handle_create_booking_page))
        .routes(routes!(
            handle_update_booking_page,
            handle_delete_booking_page
        ))
        .routes(routes!(handle_rotate_booking_page_token))
        .routes(routes!(handle_list_booked_slots))
        .routes(routes!(handle_cancel_booked_slot))
}

/// The routes of a page's address, which look at no session.
pub(super) fn public_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_public_booking_page))
        .routes(routes!(handle_claim_booking_slot))
}

/// What a booking page is told as where a token opens none.
const NOTHING: &str = "booking page";

/// The workspace of the path, for one who may host pages in it: a member who is no
/// guest, in an organization people share. A user's own space has no pages.
pub(super) fn host_of(ws: InWorkspace) -> Result<InWorkspace, AppError> {
    if ws.kind == OrgKind::Personal {
        return Err(AppError::not_found("workspace"));
    }
    ws.require_no_guest()
}

/// The page of the path, as its host names it.
pub(super) fn page_of<'a>(ws: &'a InWorkspace, page_id: &'a str) -> PageOfHost<'a> {
    PageOfHost {
        workspace_id: &ws.workspace_id,
        host_id: &ws.caller.user_id,
        page_id,
    }
}

/// The caller's booking pages
///
/// The booking pages the caller hosts on the boards of the workspace, the oldest first,
/// with their tokens. A guest, and a user's own space, has none (404).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/booking-pages",
    operation_id = "listBookingPages",
    tag = tag::FORMS,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The pages.", body = Vec<BookingPage>)),
)]
async fn handle_list_booking_pages(ws: InWorkspace) -> ApiResult {
    let ws = host_of(ws)?;
    let pages = ws
        .app
        .booking_pages(&ws.workspace_id, &ws.caller.user_id)
        .await?;
    Ok(json_response(&pages))
}

/// Make a booking page of office hours
///
/// Makes a page whose address (`/book/{token}`, the token the server makes) offers
/// whoever holds it, without an account, the slots of the caller's weekly windows
/// (`windows`, in `timeZone`, each `slotMinutes` long, up to `daysAhead` days ahead)
/// that the slots booked of the caller's pages leave free: a window may keep up to 120
/// minutes free before and after each of its slots (`bufferBeforeMinutes`,
/// `bufferAfterMinutes`; between two slots the longer of the two counts, whichever page
/// asks for it), and offer no more once the day has `maxBookingsPerDay` bookings of the
/// caller's, up to 50. Each slot booked becomes a card on
/// the board, made by nobody, due at the slot where the board has a due date property.
/// For a member who may share the board, its admins, as for its forms: an enabled page
/// is a public link of the board (403 for anybody else who sees it); a guest, a template
/// and a user's own space have none (404). A member hosts at most 10
/// pages. A page that offers slots (`enabled`) is refused with 403 and the reason
/// `public_links_off` while the organization has its public links off, and with 403
/// and the reason `sharing_disabled` where the server is configured without them.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/booking-pages",
    operation_id = "createBookingPage",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BoardId),
    request_body = BookingPageSettings,
    responses((status = 201, description = "The page, with its token.", body = BookingPage)),
)]
async fn handle_create_booking_page(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = host_of(ws)?;
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &board_id,
        ContainerPermission::Share,
        "access denied to the booking pages of the board",
    )
    .await?;
    let board = ws.app.container(&board_id).await?;
    if board.is_template || board.kind != ContainerKind::Board {
        return Err(AppError::not_found("board"));
    }
    let settings: BookingPageSettings = decode_object(&body)?;
    let page = ws
        .app
        .create_booking_page(&ws.caller.user_id, &board_id, settings)
        .await?;
    Ok(created(&page))
}

/// Change a booking page
///
/// Changes what the patch sends of the page's settings and keeps the rest. Turning the
/// page on is refused as making one that offers slots is; turning it off never is, and
/// its address then opens nothing. Slots already booked stay.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/booking-pages/{bookingPageId}",
    operation_id = "updateBookingPage",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BookingPageId),
    request_body = BookingPagePatch,
    responses((status = 200, description = "The page as it is now.", body = BookingPage)),
)]
async fn handle_update_booking_page(
    ws: InWorkspace,
    Path((_, page_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = host_of(ws)?;
    let patch: BookingPagePatch = decode_object(&body)?;
    let page = ws
        .app
        .update_booking_page(page_of(&ws, &page_id), patch)
        .await?;
    Ok(json_response(&page))
}

/// Delete a booking page
///
/// Deletes the page and its booked slots, at once: its address opens nothing. The
/// cards its bookings became stay on the board.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/booking-pages/{bookingPageId}",
    operation_id = "deleteBookingPage",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BookingPageId),
    responses((status = 204, description = "The page is deleted.")),
)]
async fn handle_delete_booking_page(
    ws: InWorkspace,
    Path((_, page_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = host_of(ws)?;
    ws.app.delete_booking_page(page_of(&ws, &page_id)).await?;
    Ok(no_content())
}

/// Give a booking page a new address
///
/// Gives the page a new token: its address before opens nothing from then on, and a
/// slot asked for under it is refused as through no page (404).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/booking-pages/{bookingPageId}/rotate-token",
    operation_id = "rotateBookingPageToken",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BookingPageId),
    responses((status = 200, description = "The page, with its new token.", body = BookingPage)),
)]
async fn handle_rotate_booking_page_token(
    ws: InWorkspace,
    Path((_, page_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = host_of(ws)?;
    let page = ws
        .app
        .rotate_booking_page_token(page_of(&ws, &page_id))
        .await?;
    Ok(json_response(&page))
}

/// The slots booked through a booking page
///
/// The slots booked through the page, the latest first, at most 500: when, who and at
/// which address, their note, the card each became, and whether it was cancelled.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/booking-pages/{bookingPageId}/slots",
    operation_id = "listBookedSlots",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BookingPageId),
    responses((status = 200, description = "The booked slots.", body = Vec<BookedSlot>)),
)]
async fn handle_list_booked_slots(
    ws: InWorkspace,
    Path((_, page_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = host_of(ws)?;
    let slots = ws.app.booked_slots(page_of(&ws, &page_id)).await?;
    Ok(json_response(&slots))
}

/// Cancel a booked slot
///
/// Cancels the slot: its time is free again, and a confirmation not yet sent is not
/// sent. The card it became stays. Cancelling a slot cancelled before changes nothing.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/booking-pages/{bookingPageId}/slots/{slotId}/cancel",
    operation_id = "cancelBookedSlot",
    tag = tag::FORMS,
    params(MemberWorkspaceId, BookingPageId, BookedSlotId),
    responses((status = 200, description = "The slot, cancelled.", body = BookedSlot)),
)]
async fn handle_cancel_booked_slot(
    ws: InWorkspace,
    Path((_, page_id, slot_id)): Path<(String, String, String)>,
) -> ApiResult {
    let ws = host_of(ws)?;
    let slot = ws
        .app
        .cancel_booked_slot(page_of(&ws, &page_id), &slot_id)
        .await?;
    Ok(json_response(&slot))
}

/// A booking page, as whoever holds its address reads it
///
/// The page's title, description and time zone, how long a slot is, and the slots it
/// offers from now on, at most 500, each as its start and end in milliseconds since the
/// Unix epoch: the slots of its host's weekly windows that the slots booked of their pages
/// leave free, with the time a window keeps around them and the most bookings a day may
/// have. Nothing else is told: not the board, its workspace or organization, who hosts the
/// page, who booked what, or why a time is not offered. No session is needed, and one that comes
/// along is not looked at. 404 unless the token opens a page that offers slots; 429 for
/// an address that has had many such answers within a minute.
#[utoipa::path(
    get,
    path = "/book/{token}",
    operation_id = "getPublicBookingPage",
    tag = tag::FORMS,
    params(BookingToken),
    security(()),
    responses((status = 200, description = "The page.", body = PublicBookingPage)),
)]
async fn handle_get_public_booking_page(at: FormAddress) -> ApiResult {
    let Some((app, _)) = at.app.enter_booking_page(&at.token).await? else {
        return Err(opens_nothing(&at));
    };
    app.note_organization();
    let Some(page) = app.public_booking_page(&at.token).await? else {
        return Err(opens_nothing(&at));
    };
    Ok(json_response(&page))
}

/// Book a slot of a booking page
///
/// Books the slot that starts at `slotStart` for `name` at `email`, with a `note` for
/// the host. The slot, a card on the page's board for it and a confirmation to the
/// address are stored in one transaction, or none of them: 400 with the reason
/// `slot_not_offered` for a time the page does not offer (or no longer offers), 409
/// with the reason `slot_taken` for a slot booked first, one closer to it than either
/// keeps free, or one of a day that has as many bookings as it may, whoever asked at the
/// same moment; an address holds at most 3 slots of a page to come. The answer is the
/// booking's identifier, the slot's start and end, and the page's time zone. No session
/// is needed, and one that comes along is not looked at. 404 unless the token opens a
/// page that offers slots; 429 for an address that asked for 30 slots within ten
/// minutes.
#[utoipa::path(
    post,
    path = "/book/{token}/slots",
    operation_id = "claimBookingSlot",
    tag = tag::FORMS,
    params(BookingToken),
    security(()),
    request_body = BookingClaim,
    responses((status = 200, description = "The slot is booked.", body = BookingClaimed)),
)]
async fn handle_claim_booking_slot(at: FormAddress, headers: HeaderMap, body: Bytes) -> ApiResult {
    let Some((app, page)) = at.app.enter_booking_page(&at.token).await? else {
        return Err(opens_nothing(&at));
    };
    app.note_organization();
    app.form_submissions().take(at.address)?;
    let claim: BookingClaim = decode_object(&body)?;
    let language = headers
        .get(ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok());
    let claimed = app
        .claim_booking_slot(&page, &at.token, &claim, language)
        .await?;
    Ok(json_response(&claimed))
}

/// The answer to an address whose token opens no page that offers slots, counted
/// against the client's address.
fn opens_nothing(at: &FormAddress) -> AppError {
    at.app.shared_reads().failed(at.address);
    AppError::not_found(NOTHING)
}
