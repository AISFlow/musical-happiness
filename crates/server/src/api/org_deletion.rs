//! An organization's deletion by its administrators (`/org/{orgId}/deletion`), taking it
//! back (`/users/me/organization-deletions`), an operator's removal of one at once, and
//! whether the organization requires passkeys (`/org/{orgId}/passkey-policy`).

use axum::body::Bytes;
use axum::extract::{Path, State};
use fvoci_model::OperatorReasonRequest;
use fvoci_model::org_deletion::{
    OrgDeletion, OrgPasskeyPolicy, OrgPasskeyPolicyChange, PendingOrgDeletionCursor,
    PendingOrgDeletionPage, ScheduleOrgDeletionRequest,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    DeletedOrgId, MemberOrgId, OrgId, PendingOrgDeletionCursorParam, PendingOrgDeletionLimit,
    PurgedOrgId,
};
use super::contract::tag;
use super::operator::{Operator, parse_limit};
use super::org::OrgAdmin;
use super::query::QueryParams;
use super::session::RequiredSession;
use super::{ApiResult, decode_object, json_response, no_content};
use crate::app::App;
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_org_deletion,
            handle_schedule_org_deletion
        ))
        .routes(routes!(handle_get_my_org_deletions))
        .routes(routes!(handle_cancel_org_deletion))
        .routes(routes!(
            handle_get_org_passkey_policy,
            handle_put_org_passkey_policy
        ))
        .routes(routes!(handle_operator_list_pending_org_deletions))
        .routes(routes!(handle_operator_purge_organization))
}

/// What deleting the organization comes to
///
/// Whether the organization can be asked to be deleted (`refusal` says why not: the
/// server's first organization, or an own space), how many days it waits
/// (`graceDays`), and whether its administrators step up with a passkey for it
/// (`requirePasskey`).
#[utoipa::path(
    get,
    path = "/org/{orgId}/deletion",
    operation_id = "getOrgDeletion",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((status = 200, description = "What deleting the organization comes to.", body = OrgDeletion)),
)]
async fn handle_get_org_deletion(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.org_deletion().await?))
}

/// Ask to delete the organization
///
/// Puts the organization out of use for 30 days, then the server removes it for good,
/// with everything in it and its files; an administrator takes the asking back until
/// then (`cancelOrgDeletion`). Nobody enters it meanwhile, and it is in no list.
/// `organizationName` is the organization's name, typed out: another is 400 naming it.
/// A member who does not administer it is 403 with the reason `admin_required`. Asked
/// of a session that stepped up in the last 15 minutes (403, `step_up_required`),
/// with a passkey where the organization requires passkeys (403,
/// `passkey_step_up_required`). The server's first organization is 409 with the reason
/// `org_deletion_refused`; an own space is 404, as nobody administers it, and so is one
/// asked to be deleted already, which is out of use (409 for one asked meanwhile).
/// Recorded in the organization's audit log and the operator's.
#[utoipa::path(
    post,
    path = "/org/{orgId}/deletion",
    operation_id = "scheduleOrgDeletion",
    tag = tag::ORGANIZATION,
    params(MemberOrgId),
    request_body = ScheduleOrgDeletionRequest,
    responses((status = 200, description = "The organization waits to be removed.", body = OrgDeletion)),
)]
async fn handle_schedule_org_deletion(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let request: ScheduleOrgDeletionRequest = decode_object(&body)?;
    let deletion = app
        .schedule_org_deletion(&session, &org_id, &request)
        .await?;
    Ok(json_response(&deletion))
}

/// Organizations that wait to be deleted
///
/// The organizations asked to be deleted that the session's account administers, the
/// soonest to go first: each with when it goes (`scheduled.purgeAfter`).
#[utoipa::path(
    get,
    path = "/users/me/organization-deletions",
    operation_id = "getMyOrgDeletions",
    tag = tag::ORGANIZATION,
    responses((status = 200, description = "The organizations that wait to be deleted.", body = Vec<OrgDeletion>)),
)]
async fn handle_get_my_org_deletions(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(&app.my_org_deletions(&session).await?))
}

/// Keep the organization
///
/// Takes back the asking to delete the organization: it is in use again as it was.
/// Asked of a session that stepped up as `scheduleOrgDeletion` is, and, where the
/// organization takes no password, one made through its provider (401, `sso_required`):
/// its administrators sign in through it while it waits. 404 for an organization that
/// does not wait to be deleted, whose 30 days are over, or that the account does not
/// administer.
#[utoipa::path(
    delete,
    path = "/users/me/organization-deletions/{orgId}",
    operation_id = "cancelOrgDeletion",
    tag = tag::ORGANIZATION,
    params(DeletedOrgId),
    responses((status = 204, description = "The organization is in use again.")),
)]
async fn handle_cancel_org_deletion(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
) -> ApiResult {
    app.cancel_org_deletion(&session, &org_id).await?;
    Ok(no_content())
}

/// The organization's passkey policy
///
/// Whether the organization requires passkeys: then its administrators step up with a
/// passkey, and no password, for its deletion, the keys of its single sign-on, AI and
/// maps, and this policy. `canRequire` says whether its plan lets it.
#[utoipa::path(
    get,
    path = "/org/{orgId}/passkey-policy",
    operation_id = "getOrgPasskeyPolicy",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((status = 200, description = "The organization's passkey policy.", body = OrgPasskeyPolicy)),
)]
async fn handle_get_org_passkey_policy(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.org_passkey_policy().await?))
}

/// Change the organization's passkey policy
///
/// Requires passkeys of the organization's administrators, or not, from a session that
/// stepped up with a passkey in the last 15 minutes (403,
/// `passkey_step_up_required`). Turning it on where the plan does not let it is 403
/// with the reason `plan_limit`. Recorded in the organization's audit log.
#[utoipa::path(
    put,
    path = "/org/{orgId}/passkey-policy",
    operation_id = "putOrgPasskeyPolicy",
    tag = tag::ORGANIZATION,
    params(OrgId),
    request_body = OrgPasskeyPolicyChange,
    responses((status = 200, description = "The organization's passkey policy.", body = OrgPasskeyPolicy)),
)]
async fn handle_put_org_passkey_policy(org: OrgAdmin, body: Bytes) -> ApiResult {
    let change: OrgPasskeyPolicyChange = decode_object(&body)?;
    let policy = org
        .app
        .put_org_passkey_policy(&org.session, &change)
        .await?;
    Ok(json_response(&policy))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct PendingOrgDeletionsQuery {
    limit: String,
    cursor: String,
}

/// List organizations waiting to be deleted
///
/// Returns one cursor-paged slice of shared organizations whose administrators scheduled
/// deletion, ordered soonest to be purged first (`purgeDueAt` ascending, then `orgId`).
/// Personal spaces and the server's system organization are never listed. Behind the
/// operator's step-up (`403` otherwise).
#[utoipa::path(
    get,
    path = "/operator/organizations/pending-deletions",
    operation_id = "operatorListPendingOrgDeletions",
    tag = tag::OPERATOR,
    params(PendingOrgDeletionLimit, PendingOrgDeletionCursorParam),
    responses((status = 200, description = "One page of organizations scheduled for deletion.", body = PendingOrgDeletionPage)),
)]
async fn handle_operator_list_pending_org_deletions(
    State(app): State<App>,
    _: Operator,
    QueryParams(query): QueryParams<PendingOrgDeletionsQuery>,
) -> ApiResult {
    let limit = parse_limit(&query.limit)?;
    let cursor = if query.cursor.trim().is_empty() {
        None
    } else {
        Some(
            query
                .cursor
                .trim()
                .parse::<PendingOrgDeletionCursor>()
                .map_err(|_| {
                    AppError::bad_request("invalid `cursor` parameter").with_parameter("cursor")
                })?,
        )
    };
    Ok(json_response(
        &app.operator_list_pending_org_deletions(cursor.as_ref(), limit)
            .await?,
    ))
}

/// Remove an organization that waits to be deleted
///
/// Removes for good, now, an organization whose administrators asked to delete it,
/// as the server does when its 30 days end: everything in it and its files, with a
/// record in `privacy_destruction_log` that names it by a digest alone, and in
/// `operator_audit_log`. 404 for one that does not wait to be deleted. Asked as the
/// other operations of the operator are: by an administrator of the server whose
/// session stepped up, with a reason (a blank one is 400, and recorded refused).
#[utoipa::path(
    post,
    path = "/operator/organizations/{orgId}/purge",
    operation_id = "operatorPurgeOrganization",
    tag = tag::OPERATOR,
    params(PurgedOrgId),
    request_body = OperatorReasonRequest,
    responses((status = 204, description = "The organization was removed.")),
)]
async fn handle_operator_purge_organization(
    State(app): State<App>,
    operator: Operator,
    Path(org_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let request: OperatorReasonRequest = decode_object(&body)?;
    let ctx = operator.ctx();
    app.operator_purge_organization(&ctx, &org_id, &request.reason)
        .await?;
    Ok(no_content())
}
