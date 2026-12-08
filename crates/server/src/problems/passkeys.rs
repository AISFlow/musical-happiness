//! The descriptions of the reasons of passkeys, of stepping up a session, and of an
//! organization's deletion.

use crate::error::Reason;

/// The descriptions of the reasons of passkeys, step-ups and an organization's deletion.
pub(super) fn describe_passkeys(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::StepUpRequired => {
            "Status 403. What was asked (making or removing a passkey, deleting or keeping \
             an organization, giving the own space to a token) asks the session to have \
             shown the account's password (`confirmPassword`) or one of its passkeys \
             (`stepUpWithPasskey`) in the last 15 minutes, and it has not. Show either and \
             send the request again."
        }
        Reason::PasskeyStepUpRequired => {
            "Status 403. Adding another passkey to an account that already has one, or \
             acting on an organization that requires passkeys (`requirePasskey`), requires \
             a passkey step-up (`stepUpWithPasskey`) in the last 15 minutes — and a \
             passkey registered via a password step-up after the organization turned \
             `requirePasskey` on waits 24 hours before satisfying that policy. Step up \
             with an eligible passkey and send the request again."
        }
        Reason::PasskeyRefused => {
            "Status 400. The answer of a passkey's ceremony does not hold: its challenge \
             was not given out, was taken before or ended (five minutes), it comes from \
             another origin or is for another server, the authenticator did not verify its \
             person, the passkey is unknown or not the account's, its signature is wrong, \
             or its counter went back (a copied passkey). The answer does not say which. \
             Start the ceremony again."
        }
        Reason::PasskeysUnavailable => {
            "Status 409. The server is at an address browsers make no passkeys for: its \
             `server_url` is not `https` with a host name, nor `http://localhost`. \
             `passkeys` of `getLoginOptions` is false."
        }
        Reason::TooManyPasskeys => {
            "Status 400, making a passkey: the account has as many as one may, which \
             `limit` tells (20). Remove one first."
        }
        Reason::OrgDeletionRefused => {
            "Status 409, scheduling an organization's deletion: it is the server's first \
             organization, which goes only with the server. `refusal` of `getOrgDeletion` \
             says `server_organization`."
        }
        _ => return None,
    })
}
