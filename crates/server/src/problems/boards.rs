//! The descriptions of the reasons of a board's computed properties (formulas and
//! rollups), of an office-hours booking page, and of an organization's webhooks.

use crate::error::Reason;

/// The descriptions of the reasons of boards, booking pages and webhooks.
pub(super) fn describe_boards(reason: Reason) -> Option<&'static str> {
    describe_computed(reason)
        .or_else(|| describe_booking(reason))
        .or_else(|| describe_webhooks(reason))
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

/// The descriptions of the reasons of an organization's webhooks.
fn describe_webhooks(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::WebhookLimit => {
            "Status 409, registering a webhook endpoint (`createWebhook`): the organization \
             has as many as one may, 10. Delete one first."
        }
        Reason::WebhookRedeliveriesPending => {
            "Status 429, asking for a webhook delivery again (`redeliverWebhook`): the \
             organization has 100 deliveries asked for again that are not yet delivered or \
             failed for good. Try again once they are; `Retry-After` says when to."
        }
        Reason::WebhookTestPending => {
            "Status 409, asking for a webhook test again (`redeliverWebhook`): another test \
             of the endpoint is still to be posted, and an endpoint has one at most. Ask \
             again once it is delivered or failed for good, or ask for a new test \
             (`testWebhook`), which answers the one still to be posted."
        }
        Reason::WebhookUrlRefused => {
            "Status 400, registering or changing a webhook endpoint: its `url` is not one \
             the server posts to. It is `https` (or, on a server that allows private \
             addresses, `http`), carries no user or password, and its host is, and \
             resolves only to, public addresses: no loopback, private network, link-local \
             (cloud metadata among them) or other special address, nor one of these \
             written as an IPv4-mapped IPv6 address. Every post checks the address again, \
             and connects only to what it checked."
        }
        _ => return None,
    })
}
