//! The descriptions of the reasons somebody is not let in for, and of what the
//! administrators of an organization or of a workspace are refused for.

use crate::error::Reason;

/// The descriptions of the reasons somebody is not let in for, and an invitation's mail is
/// not sent for.
pub(super) fn describe_invitation(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::InvitationRequired => {
            "Status 403. The server has one organization, which its first user started by \
             registering. Everybody after gets in by the link of an invitation, and this \
             registration is none."
        }
        Reason::InvitationUnavailable => {
            "Status 404. The link of the invitation lets nobody in. The answer is the same \
             whether there never was such a link, it ended after its seven days, it was \
             used as often as it may be, it was revoked, or who made it may no longer \
             invite. Ask for a new link."
        }
        Reason::TooManyRecipients => {
            "Status 400. An invitation mail request names more recipients than \
             `invitation_mail_recipients` allows (20 unless configured), which `limit` \
             tells. `errors` names `/recipients`. Nothing was sent: send fewer at a time."
        }
        Reason::InvitationMailLimit => {
            "Status 429. The workspace queued as many invitation messages within the last \
             hour as `invitation_mail_per_hour` allows (100 unless configured), counting the \
             recipients of this request. Nothing of it was sent. `Retry-After` and \
             `retryAfter` say when enough of the earlier messages are an hour old."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons the administrators of an organization or of a
/// workspace are refused for.
pub(super) fn describe_organization(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::PasswordSignInRequired => {
            "Status 401, with a session that is good, from the routes under the \
             `/w/{workspaceId}` of the user's own space: the account has a password, and \
             its space takes only sessions that showed it, while this one was made \
             through an organization's provider and has not. A provider is an \
             organization's, and the space is the person's alone. The session stays, and \
             opens what is of the organizations it opened before: give the password in \
             it (`confirmPassword`) and it opens the space too, as a session made with \
             the password (`login`) does. `getMyWorkspaces` says beforehand that it is closed so \
             (`passwordRequired`). An account without a password (`hasPassword` of \
             `getMe`) is refused nothing so. What is shared from the space by a public \
             link is read without a session and is not closed."
        }
        Reason::WorkspaceNameTaken => {
            "Status 409. Another workspace of the organization that is in use has the name; \
             one in the trash leaves its name to be taken. `errors` names `/name`, or \
             `/organizationName` where the first registration names the organization so."
        }
        Reason::TeamNameTaken => {
            "Status 409. Another team of the workspace has the name, in the same or another \
             letter case: `Design` and `DESIGN` are one name. `errors` names `/name`."
        }
        Reason::DefaultWorkspace => {
            "Status 409. The organization's default workspace, which whoever joins the \
             organization gets into, is not deleted."
        }
        Reason::LastOrgAdmin => {
            "Status 409. The change would leave the organization without an administrator. \
             Make somebody else one first. From `requestAccountDeletion`: the account is \
             the only administrator of an organization that has other people in it, or \
             of the server's own first organization, and `orgId` names that organization, \
             the first by identifier if there are several (`getAccountDeletion` lists \
             them all). Another organization that has nobody else does not stand in the \
             way: it goes with the account."
        }
        Reason::SoleOrgAdmin => {
            "Status 409, leaving or removing a member from an organization \
             (`leaveOrganization`, `removeOrgMember`): the account is its only \
             administrator, and other people are in it. Make another member its \
             administrator first (`putOrgRole`); where the others are guests of its \
             workspaces only, invite a member first. Nothing changed."
        }
        Reason::AloneInOrganization => {
            "Status 409, leaving or removing a member from an organization \
             (`leaveOrganization`, `removeOrgMember`): nobody else is in it, and it \
             would be left empty. Invite somebody to stay with it first. An organization \
             of one goes with its account when that is deleted \
             (`requestAccountDeletion`), but the server's own first one. Nothing changed."
        }
        Reason::LastInstanceAdmin => {
            "Status 409, leaving or removing a member from the server's own first \
             organization (`leaveOrganization`, `removeOrgMember`): the account is the \
             server's only administrator, which it is as an administrator of that \
             organization. Make somebody else an administrator of the organization \
             first. Nothing changed."
        }
        Reason::CannotRemoveSelf => {
            "Status 409, removing a member from an organization (`removeOrgMember`): an \
             administrator cannot remove themselves here. Leave the organization through \
             `leaveOrganization` instead. Nothing changed."
        }
        Reason::PublicLinksOff => {
            "Status 403. The organization has turned its public links off: no board of it is \
             shared by a link until they are on again. Stopping a board's sharing is not \
             refused."
        }
        Reason::CopyOutDisabled => {
            "Status 403. The organization has turned off copying containers out to another \
             organization, including to a user's personal space (`allowCopyOut`)."
        }
        Reason::ConsentChanged => {
            "Status 409, sending an intake form (`submitPublicForm`): the form's consent text \
             changed since the form was read (the `consentDigest` sent names other words), \
             or the form asks for consent where it did not (none was sent). Nothing was \
             stored. Read the form again (`getPublicForm`) and send the answers agreeing to \
             its words as they are now."
        }
        _ => return None,
    })
}
