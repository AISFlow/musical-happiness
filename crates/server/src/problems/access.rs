//! Problem descriptions for access, token, signup-valve, trash, and export errors.

use crate::error::Reason;

pub(super) fn describe_access(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::AdminRequired => "Status 403. Only an administrator of the server may do this.",
        Reason::PasswordConfirmationRequired => {
            "Status 403, on SaaS operator endpoints (`/api/v1/operator/*`) and personal archive export: the session has not confirmed its password recently. Call `confirmPassword` and retry."
        }
        Reason::ProcessingSuspended => {
            "Status 403: personal data processing for this account is suspended under PIPA Article 37. Workspace, container, API token, MCP, and WebSocket operations are blocked while `getMe`, `getMyPersonalData`, `reconsent`, account deletion, and `logout` remain available."
        }
        Reason::TeamSelfJoining => {
            "Status 403. While joined as organization administrator, you cannot add yourself to a team. Another workspace administrator may add you. Direct board roles end with the administrative joining."
        }
        Reason::GuestRoleLimit => "Status 403. A guest of a workspace has no role above editor.",
        Reason::GuestCannotJoinTeam => {
            "Status 409. A guest of a workspace cannot be added to a team: only workspace members who work there belong to one."
        }
        Reason::TokenForbiddenEndpoint => {
            "Status 403, for a request with a personal API token (`Authorization: Bearer fvoci_pat_...`) to an operation that is not open to one: what is of the account (its password, sessions, tokens, notifications and settings), of who is on what (members, invitations, groups), of what is shared (public links), and of an administrator (`/org/...`). Status 401 for the handshake of the websocket, which a token opens for nothing. A token is sent in the `Authorization` header alone; in the session cookie it opens nothing. Sign in, or do it in the app."
        }
        Reason::TokenScopeInsufficient => {
            "Status 403, for a request with a personal API token that reads only (`scope` `read`) to an operation that writes, or a WebDAV device token that is `read_only` or lacks the required scope. Make a token with the needed scope or `read_write` access."
        }
        Reason::ApiTokensDisallowed => {
            "Status 403, for a request with a personal API token to a workspace whose organization takes only sessions made through its provider and gives its workspaces to no token (`allowApiTokens` of the organization off). An administrator of it switches that on."
        }
        Reason::TokenRateLimited => {
            "Status 429, for a request with a personal API token: the token, or the tokens that reach the workspace's organization together, sent as many requests as they may in a minute. Wait for as many seconds as `Retry-After` says."
        }
        Reason::TokenExpiredForOrganization => {
            "Status 401, for a request with a personal API token to a workspace whose organization takes only sessions made through its provider: the token was made more than 90 days ago, which such an organization lets no token be, also one made to last longer before the organization took only such sessions. Its owner makes another."
        }
        Reason::TooManyApiTokens => {
            "Status 400, for making a personal API token: the account holds as many tokens that open anything (not taken back, not past their end) as one may, which `limit` tells (25). Nothing was made. Taking one back makes room."
        }
        Reason::ProviderChanged => {
            "Status 409, for making a personal API token from a session made through the organization's provider: the provider has been removed, switched off or changed since the session was made. Nothing was made, and the session stays signed in for the rest. Sign in through the provider again (`startOidcLogin`) and make the token from the session that comes of it."
        }
        Reason::EduOrInvitationRequired => {
            "Status 403: the server's signup valve is set to `edu_and_invite`. Sign up with a qualifying academic email address or an invitation link, or join the waitlist."
        }
        Reason::WaitlistOnly => {
            "Status 403: the server's signup valve is set to `waitlist`. Self-service registration is paused; join the waitlist or use a valid invitation link."
        }
        Reason::WaitlistClosed => {
            "Status 409: the waitlist is only open while the server's signup valve is set to `edu_and_invite` or `waitlist`."
        }
        Reason::ParentInTrash => {
            "Status 409: the WebDAV item's parent folder is currently in Trash. Restore the parent folder first."
        }
        Reason::NameConflict => {
            "Status 409: a live WebDAV item with the same canonical name already exists in the parent folder."
        }
        Reason::SystemOrganization => {
            "Status 409: the server's system organization cannot be deleted."
        }
        Reason::PersonalExportRateLimited => {
            "Status 429: too many personal data archive exports, or too many of its parts (`workspaceId`), which are counted apart, were requested recently. Wait for `Retry-After` seconds before retrying."
        }
        Reason::PersonalExportTooLarge => {
            "Status 503: the personal data archive would hold more than one download may send, so it was given up: nothing was sent, and the run is counted like any other. The detail names the size. Ask for the whole archive's parts one at a time (`workspaceId`); a part that is too large alone cannot be downloaded at once."
        }
        Reason::PersonalExportTooLong => {
            "Status 503: writing the personal data archive took longer than an export may take, so it was given up: nothing was sent, the export slots are free again, and the run is counted like any other. Ask for its parts one at a time (`workspaceId`), which are counted apart."
        }
        _ => return None,
    })
}
