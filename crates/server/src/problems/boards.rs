//! The descriptions of the reasons of a board's computed properties (formulas and
//! rollups), office-hours booking pages, and course/container access policies.

use crate::error::Reason;

/// The descriptions of the reasons of boards, booking pages, courses, and container access.
pub(super) fn describe_boards(reason: Reason) -> Option<&'static str> {
    describe_computed(reason)
        .or_else(|| describe_booking(reason))
        .or_else(|| describe_course_and_access(reason))
}

/// The descriptions of the reasons of a board's formulas and rollups.
fn describe_computed(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::InvalidFormula => {
            "Status 400, storing a board's card properties: the formula of a `formula` \
             property cannot be read, names a property that is not there (or a name two \
             properties have), reads a property of people, files or relations, or mixes \
             types; or is longer than 1000 characters, nested deeper than 16 or made of more \
             than 128 parts. Nothing was stored. `previewBoardFormula` tells what is wrong \
             and the character it is at."
        }
        Reason::InvalidRollup => {
            "Status 400, storing a board's card properties: a `rollup` property gathers \
             what its aggregate does not (an aggregate of the other source, a property \
             named or left out against what the aggregate reads, or one of a type it does \
             not gather). Nothing was stored."
        }
        Reason::ComputedCycle => {
            "Status 400, storing a board's card properties: formulas and rollups would read \
             each other in a circle, which no value comes out of. Nothing was stored; the \
             detail names the properties of the circle."
        }
        Reason::TooManyComputedProperties => {
            "Status 400, storing or previewing a board's computed properties: the board would \
             hold more formula and rollup properties together than `limit` allows. Remove an \
             existing computed property before adding another."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons of an office-hours booking page.
fn describe_booking(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SlotTaken => {
            "Status 409, booking a slot of a booking page (`claimBookingSlot`): someone \
             booked it, or one that overlaps it, first. Nothing was booked; read the page \
             again (`getPublicBookingPage`) and choose another slot."
        }
        Reason::SlotNotOffered => {
            "Status 400, booking a slot of a booking page: the page offers no slot that \
             starts at `slotStart` (it is past, outside the page's windows, beyond the days \
             it books ahead, or not on a step of its slots). Nothing was booked."
        }
        _ => return None,
    })
}

/// The descriptions of course-enrollment and container/workspace access refusals.
fn describe_course_and_access(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::JoinRequired => {
            "Status 403, recording personal course state (`putMyExamScore`, `deleteMyExamScore`, \
             `redistributeMyCourseSchedule`, `putUnitSchedule`, `scheduleUnitReview`, unit \
             progress, and MCP `record_unit_review`): unjoined readers of an open course must \
             join the course first (`joinContainer`)."
        }
        Reason::TemplateNotJoinable => {
            "Status 403 (`joinContainer`): templates are shared for copying rather than joining \
             directly. Copy the template into a container instead."
        }
        Reason::GuestInvitationsDisabled => {
            "Status 403 (`createInvitation` with role `guest`): guest invitations are turned off \
             for this workspace. A workspace administrator can enable them (`setGuestInvitations`)."
        }
        _ => return None,
    })
}
