//! The descriptions of the reasons of an organization's webhooks.

use crate::error::Reason;

/// The descriptions of the reasons of an organization's webhooks.
pub(super) fn describe_webhooks(reason: Reason) -> Option<&'static str> {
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
