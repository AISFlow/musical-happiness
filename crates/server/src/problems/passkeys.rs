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
            "Status 403. The organization takes a passkey to step up what its \
             administrators do (`requirePasskey` of its passkey policy): the session \
             showed a password, or nothing, in the last 15 minutes. Step up with a passkey \
             (`stepUpWithPasskey`) and send the request again."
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
             organization, or a person's own space, which go only with the server or the \
             account. `refusal` of `getOrgDeletion` says which."
        }
        _ => return None,
    })
}
