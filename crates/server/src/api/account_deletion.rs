//! Deleting the account of the session: what it comes to, asking for it, and taking
//! the asking back while the account waits.

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, SET_COOKIE};
use axum::response::IntoResponse as _;
use fvoci_model::{
    AccountDeletion, AccountDeletionAsked, CleanFilename, DeleteAccountRequest, Problem,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::address_of;
use super::contract::bodies::Binary;
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::query::QueryParams;
use super::session::{AccountSession, RightsSession};
use super::{ApiResult, decode_object, json_response, no_content};
use crate::app::{App, download, utc_day};
use crate::client_address::ClientAddress;
use crate::connection::Connection;
use crate::error::{AppError, Reason};
use crate::http_credentials;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_account_deletion,
            handle_request_account_deletion,
            handle_cancel_account_deletion
        ))
        .routes(routes!(handle_export_my_personal_data))
}

/// What deleting the account comes to
///
/// What stands in the way of deleting the account of the session, and what goes with
/// it, as things are now. The server keeps an administrator (`lastInstanceAdmin`), and
/// so does every organization that has other people in it (`soleAdminOf`): the account
/// is not deleted while either names it. An organization that has nobody but the
/// account (`organizations`) goes with it, with everything in it: its workspaces,
/// boards and wikis, their files, and its records. How much it holds (`boards`,
/// `wikis`, `files`) is told to a session that opens it, and left out for one of an
/// organization that takes only sessions made through its provider, and for the
/// account's own space where that takes only sessions made with the password
/// (`passwordRequired` of `getMyWorkspaces`). `proof` says what
/// `requestAccountDeletion` asks for.
///
/// Also answered to the session of an account that waits to be deleted, the one
/// operation besides `cancelAccountDeletion` and `logout` that such a session opens:
/// `requestedAt` and `deleteAfter` are there then, and left out otherwise.
#[utoipa::path(
    get,
    path = "/users/me/deletion",
    operation_id = "getAccountDeletion",
    tag = tag::USERS,
    responses((status = 200, description = "What deleting the account comes to.", body = AccountDeletion)),
)]
async fn handle_get_account_deletion(State(app): State<App>, account: AccountSession) -> ApiResult {
    let deletion = app
        .account_deletion(&account.session, account.leaving)
        .await?;
    Ok(json_response(&deletion))
}

/// Ask to delete the account
///
/// Puts the account of the session out of use, to be erased after thirty days
/// (`graceDays` of `getAccountDeletion`): every session of it ends, this one too, and
/// its cookie is cleared. Until it is erased, whoever signs in to the account gets a
/// session that opens nothing (every operation is 401 with the reason
/// `account_deletion_pending`) but `getAccountDeletion`, `cancelAccountDeletion` and
/// `logout`. While it waits, the account stays a member of what it is a member of,
/// shown as one, and what it wrote stays; the links of invitations it made let nobody
/// in, and it may wait past the thirty days until it is erased.
///
/// Erased, the account is gone from every organization, workspace, board and wiki; a
/// board it alone administered passes to an administrator of its workspace; nothing of
/// the person is kept, and what it wrote stays under its identifier, which
/// `getWorkspaceUsersById` answers with no name: the writer is a deleted user. An
/// organization that has nobody else goes with it, but the server's own first one,
/// whose only administrator stays as the only one of an organization with other
/// people does.
///
/// `username` is the account's handle (`username` of `getMe`), in any letter case, as a
/// check of which account goes: another is 400 naming
/// `/username`. An account with a password (`proof` is `password`) sends it: a wrong
/// one is 400 with the reason `invalid_credentials`, naming `/password`, and too many
/// are 429, as for `changePassword`. An account without one (`proof` is `sign_in`)
/// asks from a session made through a provider no more than five minutes ago:
/// otherwise 403 with the reason `sign_in_again`.
///
/// An organization that would go with the account and that takes only sessions made
/// through its provider is asked of such a session: any other is 401 with the reason
/// `sso_required` and its `orgId`. Leaving an organization is the account's own, and
/// asked of any session.
///
/// The server's only administrator stays (409, reason `last_admin`), and so does the
/// only administrator of an organization that stays when the account goes: one that
/// has other people in it, or the server's own first organization (409, reason
/// `last_org_admin`, `orgId` naming the first such organization): make somebody else
/// an administrator first.
#[utoipa::path(
    post,
    path = "/users/me/deletion",
    operation_id = "requestAccountDeletion",
    tag = tag::USERS,
    request_body = DeleteAccountRequest,
    responses(
        (
            status = 200,
            description = "The account waits to be erased.",
            body = AccountDeletionAsked,
            headers(("Set-Cookie" = String, description = "Clears the session cookie.")),
        ),
        (
            status = 429,
            description = "The password was wrong too often, or the server has too much password work to do at the moment.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "How many seconds to wait before trying again.")),
        ),
    ),
)]
async fn handle_request_account_deletion(
    State(app): State<App>,
    RightsSession(session): RightsSession,
    client: Option<Extension<ClientAddress>>,
    body: Bytes,
) -> ApiResult {
    let request: DeleteAccountRequest = decode_object(&body)?;
    request.validate()?;
    let asked: AccountDeletionAsked = app
        .request_account_deletion(&session, &request, address_of(client))
        .await?;
    let mut response = json_response(&asked);
    response.headers_mut().insert(
        SET_COOKIE,
        http_credentials::clear_cookie_header(app.authenticator().session_cookie()),
    );
    Ok(response)
}

/// Take back the asking to delete the account
///
/// Puts the account of the session in use again, as it was: for the session of an
/// account that waits to be deleted, which opens everything again from the next
/// request. A session of an account that does not wait is 409 (`account_deletion_not_pending`),
/// and so is one whose account is being erased already.
#[utoipa::path(
    delete,
    path = "/users/me/deletion",
    operation_id = "cancelAccountDeletion",
    tag = tag::USERS,
    responses((status = 204, description = "The account is in use again.")),
)]
async fn handle_cancel_account_deletion(
    State(app): State<App>,
    account: AccountSession,
) -> ApiResult {
    if account.leaving.is_none() {
        return Err(
            AppError::conflict("the account does not wait to be deleted")
                .with_reason(Reason::AccountDeletionNotPending),
        );
    }
    app.cancel_account_deletion(&account.session.user_id)
        .await?;
    Ok(no_content())
}

/// Which part of the personal data archive is asked for.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct PersonalExportPart {
    /// The one workspace whose containers the archive holds the caller's own records
    /// of, with the profile and the caller's own study and course records of its
    /// organization: for an archive too large to write whole. A workspace the session
    /// does not let the caller in is 404.
    workspace_id: Option<String>,
}

/// Download own portable personal data archive (PIPA Article 35)
///
/// Streams a UTF-8 NFC `.zip` archive directly to the authenticated owner's browser in
/// bounded memory, of the caller's own records and of no one else's
/// (`profile/personal-data.json`; of each live container that holds something the
/// caller made or wrote: the cards they wrote (boards JSON), the wiki pages, journal
/// entries, course units and trip notes they wrote (Markdown), the outline of what they
/// wrote of a course (JSON), and the comments and inline comment messages they wrote
/// (JSON). Whether they may read the container now decides what of it goes: while they
/// may, its frame goes with their records (its title, a board's card properties, and
/// of a course or trip they made its schedule or `trip.json`, with its settings,
/// travelers and expenses); once they may not, only the blocks they wrote and were the
/// last to write go, as stored, in a folder named by the container's identifier and
/// without its frame, and `manifest.json` counts the others under `leftOut` without
/// naming them. Their own time, study and course records JSON, with their attendance,
/// exam scores and unit notes, name a course, meeting or exam only where they may read
/// the course; and owner-only personal Diary Markdown entries), of every workspace the
/// session lets the caller in, or with `workspaceId` of that one alone: the parts, one
/// a workspace, hold together what the whole archive holds. What another member wrote
/// is in no archive but theirs. `manifest.json` lists under `partial` the folders of
/// containers that went to the trash while they were written, and of the study data
/// of an organization the session stopped opening, which hold what was read of them.
/// Requires recent password confirmation (`confirmPassword`) or a fresh SSO sign-in
/// for passwordless accounts (403 with reason `sign_in_again` past it), and is
/// rate-limited per user, the whole archive and its parts each by an hourly allowance
/// of its own (429 with reason `personal_export_rate_limited`). A run that fails is not
/// counted, but for one given up at its time or its size. Whether the session still
/// lets the caller in, whether each container is still live and whether they may read
/// it are asked again before each read: a session that ends, or that a workspace's
/// organization no longer takes, stops the run (401). An archive that takes longer to
/// write than an export may take is given up (503 with reason
/// `personal_export_too_long`): its parts are to be asked for one at a time. So is one
/// that would hold more than one download may send (503 with reason
/// `personal_export_too_large`, whose detail names the size); a part that would alone
/// is too large to download at once. The archive is in ZIP64.
#[utoipa::path(
    get,
    path = "/users/me/personal-data/export",
    operation_id = "exportMyPersonalData",
    tag = tag::USERS,
    params(PersonalExportPart),
    responses(
        (
            status = 200,
            description = "Streaming UTF-8 NFC ZIP archive of the caller's personal data.",
            body = inline(Binary),
            content_type = "application/zip",
            headers(
                ("Content-Length" = u64, description = "The size of the ZIP archive in bytes."),
                ("Content-Disposition" = String, description = "`attachment; filename=\"fvoci-my-data-YYYY-MM-DD.zip\"; filename*=UTF-8''fvoci-my-data-YYYY-MM-DD.zip`."),
            ),
        ),
        (
            status = 429,
            description = "Export slot busy or per-user personal export rate limit reached.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying.")),
        ),
        (
            status = 401,
            description = "The session ended, or no longer opens a workspace, while the archive was written; nothing was sent.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "The workspace of the part asked for is not one the session lets the caller in.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "The archive took longer to write than an export may take (`personal_export_too_long`), or would hold more than one download may send (`personal_export_too_large`, its detail naming the size); nothing was sent. The whole archive's parts are to be asked for one at a time; a part too large alone cannot be downloaded at once.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_export_my_personal_data(
    State(app): State<App>,
    RightsSession(session): RightsSession,
    QueryParams(part): QueryParams<PersonalExportPart>,
    connection: Option<Extension<ConnectInfo<Connection>>>,
) -> ApiResult {
    let (archive, slot) = app
        .export_my_personal_data(&session, part.workspace_id.as_deref())
        .await?;
    let name = format!("fvoci-my-data-{}.zip", utc_day(crate::auth::now_millis()));
    let filename = CleanFilename::parse(&name)
        .map_err(|e| AppError::internal(format_args!("invalid export filename: {e}")))?;
    let disposition = content_disposition(Disposition::Attachment, &filename)?;
    let size = archive.size;
    let breaker = connection.and_then(|Extension(ConnectInfo(c))| c.breaker);
    let stream = download(archive, slot, app.config().export_stall(), move || {
        if let Some(breaker) = breaker {
            breaker.cut();
        }
    });
    Ok((
        [
            (CONTENT_TYPE, HeaderValue::from_static("application/zip")),
            (CONTENT_LENGTH, HeaderValue::from(size)),
            disposition,
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}
