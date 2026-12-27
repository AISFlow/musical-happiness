//! MCP tools for what people outside a workspace fill in: `list_booking_links`,
//! `list_bookings`, `set_booking_status` and `list_board_forms`.
//!
//! Each asks what the route of the same thing asks, of the same functions ([`host_of`],
//! [`admin_of`]). The token of a page or a form is its public address, by which anybody
//! books or sends a card: it is not told, as an agent that only reads could write by it.

use fvoci_model::scheduling::booking::{
    BookedSlot, BookingPage, BookingPageSettings, BookingStatus,
};
use fvoci_model::{ApiTokenScope, BoardForm, ContainerKinds};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::arguments::WorkspaceArguments;
use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::board_forms::admin_of;
use crate::api::booking_pages::{host_of, page_of};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};

/// How many bookings `list_bookings` gives unless told, and at most.
const BOOKINGS_GIVEN: usize = 50;
const BOOKINGS_GIVEN_MAX: usize = 200;
/// How many bookings the application reads of one link, the latest first.
const BOOKINGS_READ: usize = 500;

/// Arguments for `list_bookings`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListBookingsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Only the bookings of this link (`list_booking_links`); of every link of the caller
    /// if left out.
    #[serde(default)]
    booking_link_id: Option<String>,
    /// Only the bookings that end after this time, in milliseconds since the Unix epoch.
    #[serde(default)]
    from: Option<i64>,
    /// Only the bookings that start by this time, in milliseconds since the Unix epoch.
    #[serde(default)]
    to: Option<i64>,
    /// Only the bookings that hold their time, or only the cancelled ones.
    #[serde(default)]
    #[schema(inline)]
    status: Option<BookingStatus>,
    /// How many bookings to give (1 to 200; 50 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 200)]
    limit: Option<usize>,
}

/// What a booking may be set to: a time is booked by whoever asks for it, and a booking
/// cancelled does not come back.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
enum NewBookingStatus {
    /// Its time is free again.
    Cancelled,
}

/// Arguments for `set_booking_status`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SetBookingStatusArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The link it was booked through (`bookingLinkId` of `list_bookings`).
    booking_link_id: String,
    /// The booking (`list_bookings`).
    booking_id: String,
    #[schema(inline)]
    status: NewBookingStatus,
}

/// Arguments for `list_board_forms`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListBoardFormsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The board, one the caller administers.
    board_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BookingLink {
    id: String,
    board_id: String,
    #[serde(flatten)]
    settings: BookingPageSettings,
    description_truncated: bool,
    created_at: i64,
    updated_at: i64,
}

impl BookingLink {
    /// `page` without its token, its description cut to what is left of `budget`.
    fn told(mut page: BookingPage, budget: &mut TextBudget) -> Self {
        let description_truncated = budget.cut(&mut page.settings.description);
        Self {
            id: page.id,
            board_id: page.board_id,
            settings: page.settings,
            description_truncated,
            created_at: page.created_at,
            updated_at: page.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BookingLinks {
    booking_links: Vec<BookingLink>,
}

/// A booking as an agent is told of it: never the guest's email.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Booking {
    id: String,
    #[serde(rename = "bookingLinkId")]
    link_id: String,
    starts_at: i64,
    ends_at: i64,
    guest_name: String,
    note: String,
    note_truncated: bool,
    /// The card it became; `null` once that card is gone.
    card_id: Option<String>,
    status: BookingStatus,
    created_at: i64,
}

impl Booking {
    /// `slot`, its note cut to what is left of `budget`.
    fn told(mut slot: BookedSlot, budget: &mut TextBudget) -> Self {
        let note_truncated = budget.cut(&mut slot.note);
        Self {
            id: slot.id,
            link_id: slot.page_id,
            starts_at: slot.slot_start,
            ends_at: slot.slot_end,
            guest_name: slot.guest_name,
            note: slot.note,
            note_truncated,
            card_id: Some(slot.card_id).filter(|id| !id.is_empty()),
            status: slot.status,
            created_at: slot.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct Bookings {
    bookings: Vec<Booking>,
    truncated: bool,
}

#[derive(Debug, Serialize)]
struct ChangedBooking {
    booking: Booking,
}

#[derive(Debug, Serialize)]
struct BoardForms {
    forms: Vec<IntakeForm>,
}

/// An intake form: what it asks, and how many cards it took.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IntakeForm {
    id: String,
    title: String,
    description: String,
    description_truncated: bool,
    enabled: bool,
    fields: Vec<AskedField>,
    consent_required: bool,
    submission_count: u64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AskedField {
    property_id: String,
    label: String,
    required: bool,
}

/// Lists the links by which people book the caller's time.
pub(super) async fn list_booking_links(
    app: &App,
    caller: &Caller,
    arguments: WorkspaceArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    let ws = host_of(ws)?;
    let pages = ws
        .app
        .booking_pages(&ws.workspace_id, &ws.caller.user_id)
        .await?;
    let mut budget = TextBudget::new();
    Ok(to_json(&BookingLinks {
        booking_links: pages
            .into_iter()
            .map(|page| BookingLink::told(page, &mut budget))
            .collect(),
    })?)
}

/// Which bookings are asked for.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BookingsAsked<'a> {
    /// Those of this link, or of every link of the caller.
    pub(super) link: Option<&'a str>,
    /// Those that end after this time.
    pub(super) from: Option<i64>,
    /// Those that start by this time.
    pub(super) to: Option<i64>,
    pub(super) status: Option<BookingStatus>,
}

/// The bookings of the caller's links that `asked` chooses, the latest first, and whether
/// a link has more than are read of it. For a workspace entered as [`host_of`] lets in.
/// A member hosts at most `BOOKING_PAGES_PER_HOST_MAX` links (10), so no more are read.
pub(super) async fn bookings_of(
    ws: &InWorkspace,
    asked: BookingsAsked<'_>,
) -> Result<(Vec<BookedSlot>, bool), ToolError> {
    let links = match asked.link {
        Some(link) => vec![link.to_owned()],
        None => ws
            .app
            .booking_pages(&ws.workspace_id, &ws.caller.user_id)
            .await?
            .into_iter()
            .map(|page| page.id)
            .collect(),
    };
    let mut found = Vec::new();
    let mut more = false;
    for link in &links {
        let slots = ws.app.booked_slots(page_of(ws, link)).await?;
        more |= slots.len() >= BOOKINGS_READ;
        found.extend(slots.into_iter().filter(|slot| {
            asked.from.is_none_or(|from| slot.slot_end > from)
                && asked.to.is_none_or(|to| slot.slot_start <= to)
                && asked.status.is_none_or(|status| slot.status == status)
        }));
    }
    found.sort_by(|a, b| (b.slot_start, &b.id).cmp(&(a.slot_start, &a.id)));
    Ok((found, more))
}

/// Lists what was booked through the caller's links.
pub(super) async fn list_bookings(
    app: &App,
    caller: &Caller,
    arguments: ListBookingsArguments,
) -> Result<McpPayload, ToolError> {
    let limit = arguments.limit.unwrap_or(BOOKINGS_GIVEN);
    if !(1..=BOOKINGS_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 200"));
    }
    if let (Some(from), Some(to)) = (arguments.from, arguments.to)
        && to < from
    {
        return Err(ToolError::arguments("to is before from"));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    let ws = host_of(ws)?;
    let asked = BookingsAsked {
        link: arguments.booking_link_id.as_deref(),
        from: arguments.from,
        to: arguments.to,
        status: arguments.status,
    };
    let (mut found, more) = bookings_of(&ws, asked).await?;
    let truncated = more || found.len() > limit;
    found.truncate(limit);
    let mut budget = TextBudget::new();
    Ok(to_json(&Bookings {
        bookings: found
            .into_iter()
            .map(|slot| Booking::told(slot, &mut budget))
            .collect(),
        truncated,
    })?)
}

/// Cancels a booking of one of the caller's links.
pub(super) async fn set_booking_status(
    app: &App,
    caller: &Caller,
    arguments: SetBookingStatusArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::BOARDS,
    )
    .await?;
    let ws = host_of(ws)?;
    let link = page_of(&ws, &arguments.booking_link_id);
    let slot = match arguments.status {
        NewBookingStatus::Cancelled => {
            ws.app
                .cancel_booked_slot(link, &arguments.booking_id)
                .await?
        }
    };
    Ok(to_json(&ChangedBooking {
        booking: Booking::told(slot, &mut TextBudget::new()),
    })?)
}

/// Lists the intake forms of a board, for its admins.
pub(super) async fn list_board_forms(
    app: &App,
    caller: &Caller,
    arguments: ListBoardFormsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    admin_of(&ws, &arguments.board_id).await?;
    let forms = ws.app.board_forms(&arguments.board_id).await?;
    let mut budget = TextBudget::new();
    let forms = forms
        .into_iter()
        .map(|form| intake_form(form, &mut budget))
        .collect();
    Ok(to_json(&BoardForms { forms })?)
}

/// `form` without its token, its description cut to what is left of `budget`.
fn intake_form(form: BoardForm, budget: &mut TextBudget) -> IntakeForm {
    let mut settings = form.settings;
    let description_truncated = budget.cut(&mut settings.description);
    IntakeForm {
        id: form.id,
        title: settings.title,
        description: settings.description,
        description_truncated,
        enabled: settings.enabled,
        fields: settings
            .fields
            .into_iter()
            .map(|field| AskedField {
                property_id: field.property_id,
                label: field.label,
                required: field.required,
            })
            .collect(),
        consent_required: settings.consent_required,
        submission_count: form.submission_count,
        created_at: form.created_at,
        updated_at: form.updated_at,
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::scheduling::booking::BOOKING_NOTE_MAX_CHARS;

    use super::*;
    use crate::api::mcp::reads::MAX_FILE_TEXT_BYTES;

    #[test]
    fn the_notes_of_one_answer_share_the_text_it_holds() {
        let slot = BookedSlot {
            id: String::new(),
            page_id: String::new(),
            slot_start: 0,
            slot_end: 1,
            guest_name: "ada".to_owned(),
            guest_email: "ada@example.com".to_owned(),
            note: "가".repeat(BOOKING_NOTE_MAX_CHARS),
            card_id: String::new(),
            status: BookingStatus::Booked,
            created_at: 0,
        };
        let mut budget = TextBudget::new();
        let told: Vec<Booking> = std::iter::repeat_n(slot, BOOKINGS_GIVEN_MAX)
            .map(|slot| Booking::told(slot, &mut budget))
            .collect();
        let bytes: usize = told.iter().map(|booking| booking.note.len()).sum();
        assert!(bytes <= MAX_FILE_TEXT_BYTES, "{bytes}");
        assert!(!told[0].note_truncated);
        assert!(told.last().is_some_and(|booking| booking.note_truncated));
        assert_eq!(told[0].card_id, None, "its card is gone");
    }
}
