//! MCP tools for what people outside a workspace fill in: `list_booking_links`,
//! `list_bookings`, `set_booking_status` and `list_board_forms`.
//!
//! Each asks what the route of the same thing asks, of the same functions ([`host_of`],
//! [`admin_of`]). The token of a page or a form is its public address, by which anybody
//! books or sends a card: it is not told, as an agent that only reads could write by it.

use fvoci_model::scheduling::booking::{
    BookedSlot, BookingPage, BookingPageSettings, BookingStatus,
};
use fvoci_model::{
    ApiTokenScope, BoardForm, ConditionMode, ContainerKinds, FieldCondition, FormField,
};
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
use crate::error::AppError;

/// How many bookings `list_bookings` gives unless told, and at most.
const BOOKINGS_GIVEN: usize = 50;
const BOOKINGS_GIVEN_MAX: usize = 200;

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

/// A booking as an agent is told of it: the slot's record without the guest's email.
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
    /// Whether a form is told of in part (`descriptionTruncated`, `fieldsTruncated`).
    truncated: bool,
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
    #[serde(flatten)]
    asked: AskedFields,
    consent_required: bool,
    submission_count: u64,
    created_at: i64,
    updated_at: i64,
}

/// What a form asks, told among its other members.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AskedFields {
    fields: Vec<AskedField>,
    /// Whether the form asks for more than `fields`.
    fields_truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AskedField {
    property_id: String,
    /// Empty where the field is called as its property is.
    label: String,
    required: bool,
    /// What it waits for to be shown: of the answers to earlier fields, every one of these
    /// or any (`conditionMode`); with none, it always is.
    conditions: Vec<FieldCondition>,
    condition_mode: ConditionMode,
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
#[derive(Debug, Clone, Copy)]
pub(super) struct BookingsAsked<'a> {
    /// Those of this link, or of every link of the caller.
    pub(super) link: Option<&'a str>,
    /// Those that end after the one time and start by the other.
    pub(super) window: (Option<i64>, Option<i64>),
    pub(super) status: Option<BookingStatus>,
}

/// The bookings of the caller's links that `asked` chooses, the latest first and at most
/// `limit`, and whether there are more. For a workspace entered as [`host_of`] lets in.
pub(super) async fn bookings_of(
    ws: &InWorkspace,
    asked: BookingsAsked<'_>,
    limit: usize,
) -> Result<(Vec<BookedSlot>, bool), AppError> {
    let host = (ws.workspace_id.as_str(), ws.caller.user_id.as_str());
    ws.app
        .booked_slots_between(host, asked.link, asked.window, asked.status, limit)
        .await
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
        window: (arguments.from, arguments.to),
        status: arguments.status,
    };
    let (found, truncated) = bookings_of(&ws, asked, limit).await?;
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
        .collect::<Result<Vec<_>, _>>()?;
    let truncated = forms
        .iter()
        .any(|form| form.description_truncated || form.asked.fields_truncated);
    Ok(to_json(&BoardForms { forms, truncated })?)
}

/// `form` without its token, its description cut to what is left of `budget`, and as many
/// of its fields as fit in the rest.
fn intake_form(form: BoardForm, budget: &mut TextBudget) -> Result<IntakeForm, AppError> {
    let mut settings = form.settings;
    let description_truncated = budget.cut(&mut settings.description);
    Ok(IntakeForm {
        id: form.id,
        title: settings.title,
        description: settings.description,
        description_truncated,
        enabled: settings.enabled,
        asked: asked_fields(settings.fields, budget)?,
        consent_required: settings.consent_required,
        submission_count: form.submission_count,
        created_at: form.created_at,
        updated_at: form.updated_at,
    })
}

/// The first of `fields`, each whole, that fit in what is left of `budget`.
fn asked_fields(fields: Vec<FormField>, budget: &mut TextBudget) -> Result<AskedFields, AppError> {
    let of_form = fields.len();
    let mut given = Vec::with_capacity(of_form);
    for field in fields {
        let conditions = field.show_when.into_iter().chain(field.conditions);
        let field = AskedField {
            property_id: field.property_id,
            label: field.label,
            required: field.required,
            conditions: conditions.collect(),
            condition_mode: field.condition_mode,
        };
        if !budget.takes(to_json(&field)?.0.to_string().len()) {
            break;
        }
        given.push(field);
    }
    Ok(AskedFields {
        fields_truncated: given.len() < of_form,
        fields: given,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fvoci_model::scheduling::booking::BOOKING_NOTE_MAX_CHARS;
    use fvoci_model::{BoardFormSettings, FORM_FIELDS_MAX};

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

    #[test]
    fn a_form_past_the_text_of_an_answer_keeps_its_first_fields_whole() {
        let field = FormField {
            property_id: "steps".to_owned(),
            label: "가".repeat(200),
            show_when: Some(FieldCondition::default()),
            conditions: vec![FieldCondition::default()],
            condition_mode: ConditionMode::Any,
            ..FormField::default()
        };
        let form = BoardForm {
            id: String::new(),
            board_id: String::new(),
            token: "the-secret-of-its-address".to_owned(),
            settings: BoardFormSettings {
                fields: vec![field; FORM_FIELDS_MAX],
                ..BoardFormSettings::default()
            },
            assignment_counts: BTreeMap::new(),
            submission_count: 0,
            created_by: String::new(),
            created_at: 0,
            updated_at: 0,
        };
        let told = intake_form(form, &mut TextBudget::new()).expect("told");
        assert!(told.asked.fields_truncated && !told.asked.fields.is_empty());
        for field in &told.asked.fields {
            assert_eq!((field.label.len(), field.conditions.len()), (600, 2));
        }
        let said = to_json(&told).expect("JSON").0;
        assert_eq!(said["fieldsTruncated"], true, "beside its other members");
        let said = said.to_string();
        assert!(said.len() < MAX_FILE_TEXT_BYTES + 1_000);
        assert!(!said.contains("the-secret") && said.contains(r#""conditionMode":"any""#));
    }
}
