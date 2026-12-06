//! The webhooks of an organization, for its administrators: the endpoints, their
//! secrets, a test, and the log of the deliveries. A secret is answered once, by the
//! operation that made it.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{
    IssuedWebhookEndpoint, NewWebhookEndpoint, Problem, WebhookDelivery, WebhookEndpoint,
    WebhookEndpointPatch, WebhookEvent,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{OrgId, Page, PerPage, WebhookEventId, WebhookId};
use super::contract::tag;
use super::org::OrgAdmin;
use super::query::{PagingQuery, QueryParams};
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_webhooks, handle_create_webhook))
        .routes(routes!(
            handle_get_webhook,
            handle_patch_webhook,
            handle_delete_webhook
        ))
        .routes(routes!(handle_rotate_webhook_secret))
        .routes(routes!(handle_test_webhook))
        .routes(routes!(handle_list_webhook_deliveries))
        .routes(routes!(handle_redeliver_webhook))
}

/// The webhook endpoints of an organization
///
/// The oldest first. A secret is never among them.
#[utoipa::path(
    get,
    path = "/org/{orgId}/webhooks",
    operation_id = "listWebhooks",
    tag = tag::WEBHOOKS,
    params(OrgId),
    responses((status = 200, description = "The endpoints.", body = Vec<WebhookEndpoint>)),
)]
async fn handle_list_webhooks(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.webhook_endpoints().await?))
}

/// Register a webhook endpoint
///
/// Posts the events of `events` to `url` from now on: of the whole organization, or of
/// the workspace `workspaceId` alone (which hears of no member). The address is
/// `https` and at a public address (400 `webhook_url_refused` otherwise; a server that
/// allows private addresses takes `http` too). The answer has the signing secret, this
/// once: it is stored sealed with the server's key (409 `secret_key_required` without
/// one). An organization has at most 10 endpoints (409 `webhook_limit`); an account's
/// own space has none: it has no administrator here, and is answered 404, as every
/// route of the webhooks is.
#[utoipa::path(
    post,
    path = "/org/{orgId}/webhooks",
    operation_id = "createWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId),
    request_body = NewWebhookEndpoint,
    responses((status = 201, description = "The endpoint, and its secret told this once.", body = IssuedWebhookEndpoint)),
)]
async fn handle_create_webhook(org: OrgAdmin, body: Bytes) -> ApiResult {
    let new: NewWebhookEndpoint = decode_object(&body)?;
    let issued = org
        .app
        .create_webhook_endpoint(&org.org_id, &org.session.user_id, &new)
        .await?;
    Ok(created(&issued))
}

/// A webhook endpoint
#[utoipa::path(
    get,
    path = "/org/{orgId}/webhooks/{webhookId}",
    operation_id = "getWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId),
    responses((status = 200, description = "The endpoint.", body = WebhookEndpoint)),
)]
async fn handle_get_webhook(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
) -> ApiResult {
    Ok(json_response(&org.app.webhook_endpoint(&webhook_id).await?))
}

/// Change a webhook endpoint
///
/// What is left out stays; a member is never `null` (400). `enabled` true turns it on
/// again and forgets its failures, and what it is owed is due at once; false turns it
/// off, and nothing is posted to it until it is on (its deliveries are due at no time,
/// `nextAttemptAt` none). A change reaches every delivery but one whose post is under
/// way as it is made, which goes out as it began: at the address before, and signed
/// with the secret it had.
#[utoipa::path(
    patch,
    path = "/org/{orgId}/webhooks/{webhookId}",
    operation_id = "patchWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId),
    request_body = WebhookEndpointPatch,
    responses((status = 200, description = "The endpoint as it is now.", body = WebhookEndpoint)),
)]
async fn handle_patch_webhook(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let patch: WebhookEndpointPatch = decode_object(&body)?;
    let endpoint = org
        .app
        .change_webhook_endpoint(&webhook_id, &org.session.user_id, &patch)
        .await?;
    Ok(json_response(&endpoint))
}

/// Delete a webhook endpoint
///
/// With its log. What it was owed is not posted.
#[utoipa::path(
    delete,
    path = "/org/{orgId}/webhooks/{webhookId}",
    operation_id = "deleteWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId),
    responses((status = 204, description = "It is gone.")),
)]
async fn handle_delete_webhook(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
) -> ApiResult {
    org.app
        .delete_webhook_endpoint(&webhook_id, &org.session.user_id)
        .await?;
    Ok(no_content())
}

/// Give a webhook endpoint a new secret
///
/// The answer has it, this once. For a day the old one signs beside it: every post has a
/// second `v1`, by the old secret, so that a receiver not yet given the new one still
/// takes it; then the new one signs alone. Rotated again within the day, the one it
/// replaces signs beside the new one and the one before that signs no more: a rotation
/// ends a secret that may have leaked. A post under way as it is rotated goes out
/// signed as it began (409 `secret_key_required` without the server's key).
#[utoipa::path(
    post,
    path = "/org/{orgId}/webhooks/{webhookId}/rotate-secret",
    operation_id = "rotateWebhookSecret",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId),
    responses((status = 200, description = "The endpoint, and its new secret told this once.", body = IssuedWebhookEndpoint)),
)]
async fn handle_rotate_webhook_secret(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
) -> ApiResult {
    let issued = org
        .app
        .rotate_webhook_secret(&org.org_id, &webhook_id, &org.session.user_id)
        .await?;
    Ok(json_response(&issued))
}

/// Send a webhook endpoint a test
///
/// An event of the type `webhook.test`, posted within seconds as any event is, and
/// logged with the others. The answer is the event. An endpoint has one test still to
/// be posted at most: asked for another, the answer is that one, made due now unless
/// its post is under way. 409 for an endpoint that is off.
#[utoipa::path(
    post,
    path = "/org/{orgId}/webhooks/{webhookId}/test",
    operation_id = "testWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId),
    responses((status = 202, description = "The event, owed to the endpoint.", body = WebhookEvent)),
)]
async fn handle_test_webhook(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
) -> ApiResult {
    let event = org
        .app
        .test_webhook_endpoint(&org.org_id, &webhook_id, &org.session.user_id)
        .await?;
    Ok(axum::response::IntoResponse::into_response((
        axum::http::StatusCode::ACCEPTED,
        axum::Json(event),
    )))
}

/// The log of a webhook endpoint
///
/// One page of its deliveries, the newest first: each with its state, how many times
/// it was tried, and how the latest try went (the status the endpoint answered, how
/// long it took, why it failed). A delivery is kept `webhook_retention_days` after it
/// was settled.
#[utoipa::path(
    get,
    path = "/org/{orgId}/webhooks/{webhookId}/deliveries",
    operation_id = "listWebhookDeliveries",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId, Page, PerPage),
    responses((status = 200, description = "The deliveries of the page.", body = Vec<WebhookDelivery>)),
)]
async fn handle_list_webhook_deliveries(
    org: OrgAdmin,
    Path((_, webhook_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    let paging = query.into_list_page()?;
    Ok(json_response(
        &org.app.webhook_deliveries(&webhook_id, paging).await?,
    ))
}

/// Deliver an event again
///
/// Makes the delivery due now, with every try again, however it went: under the same
/// event identifier, which a receiver that took it already knows. 409 for an endpoint
/// that is off, and `webhook_test_pending` for a test while another test of the endpoint
/// is still to be posted; 429 while the organization has 100 deliveries asked for
/// again that are not yet delivered or failed for good.
#[utoipa::path(
    post,
    path = "/org/{orgId}/webhooks/{webhookId}/deliveries/{eventId}/redeliver",
    operation_id = "redeliverWebhook",
    tag = tag::WEBHOOKS,
    params(OrgId, WebhookId, WebhookEventId),
    responses(
        (status = 204, description = "It is due."),
        (
            status = 429,
            description = "Too many deliveries asked for again (`webhook_redeliveries_pending`). `retryAfter`, and the `Retry-After` header, say how long to wait.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "How many seconds to wait before trying again.")),
        ),
    ),
)]
async fn handle_redeliver_webhook(
    org: OrgAdmin,
    Path((_, webhook_id, event_id)): Path<(String, String, String)>,
) -> ApiResult {
    org.app
        .redeliver_webhook(&webhook_id, &event_id, &org.session.user_id)
        .await?;
    Ok(no_content())
}
