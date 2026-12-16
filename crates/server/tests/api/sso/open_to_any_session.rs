//! The operations of the contract that a session which does not open the organization
//! still reaches, for the sweep of `nothing_of_the_organization_is_reached_around_the_wall`.

/// The operations of the contract that are the account's own, come before there is a
/// session, or read a board, wiki, course, trip or journal by its public link, which asks
/// for none: what a session that does not open the organization still does.
pub(super) const OPEN_TO_ANY_SESSION: &[&str] = &[
    // Deleting the account is the account's own, and so is leaving an organization by
    // it. An organization that would go with the account is asked for
    // (`account_deletion::an_organization_behind_the_wall_does_not_go_by_a_password`).
    "cancelAccountDeletion",
    // The account's address is the account's own: asked to change under its password
    // (`requestEmailChange`), and changed by whoever holds the link mailed to the new
    // one, signed in or not (`email_change`).
    "cancelEmailChange",
    "changePassword",
    // Confirming an email or EDU link asks for no session.
    "completeEduVerification",
    "completeEmailVerification",
    // Password confirmation opens only the account's own space (`confirmed_password`).
    "confirmEmailChange",
    "confirmPassword",
    // Recovering a password asks for no session; what it changes is the account's own.
    "completePasswordReset",
    // The account's personal API tokens are the account's own: a workspace of an
    // organization the session does not open is given to none
    // (`api_tokens::an_organization_that_takes_no_password_gives_its_workspaces_to_tokens_while_it_lets`).
    "createApiToken",
    // The account's personal `.ics` calendar feed management is the account's own, and
    // the secret-token `.ics` endpoint skips SSO-walled organizations and personal spaces
    // (checked live below).
    "createCalendarFeed",
    // Starting an organization is the account's own: the new one is no part of the
    // organization the session does not open, and nothing of that one is read for it.
    "createOrganization",
    "deleteCalendarFeed",
    // Personal time entries live across organizations, leaving out any organization the
    // session does not open (`time_entries_obey_the_sso_wall`, `time_entries_isolation`):
    // `startTimeEntry` and `createTimeEntry` stay in the sweep below targeting the walled
    // organization's card.
    "deleteTimeEntry",
    // The secret accounting data module answers every caller without access — including
    // a session that does not open an organization behind the SSO wall — with the
    // no-route 404 rather than `401 sso_required`, so feature existence is never
    // disclosed (`accounting_data::an_organization_behind_the_sso_wall_keeps_the_module_behind_it`).
    "exportAccountingExtraction",
    // The two ends of a sign-in held for a browser come before there is a session, as
    // the sign-in itself does: they look at the browser's cookie of it, and at none.
    "finishHeldOidcLogin",
    "finishOidcLogin",
    "getAccountingDataStatus",
    "getAccountingDictionary",
    "getClientConfig",
    "getAccountDeletion",
    // Aggregates across organizations opened by the session, excluding walled organizations
    // and counting their locked workspaces (`lockedWorkspaceCount`).
    "getAccountToday",
    "getActiveTimeEntry",
    "getApiTokens",
    // Session bootstrap is the account's own (`getMe`, `getMyWorkspaces`, `getUserSettings`,
    // `getClientConfig` in one snapshot): workspaces of an organization the session does not
    // open are still listed with `ssoRequired: true` and leak nothing else of it.
    "getBootstrap",
    "getCalendarFeed",
    "getCalendarFeedIcs",
    "getClientState",
    // The account's WebDAV device tokens are the account's own, as its API tokens are:
    // one is made for an organization the session opens alone (`createDavToken`, asked
    // below with the organization named), and the list names no content of any.
    "getDavTokens",
    "getLoginOptions",
    "getMe",
    "getMyIdentities",
    // Lists across organizations, leaving out the boards of one the session does not
    // open: asked below.
    // Listing the account's organizations is the account's own, so settings can show
    // and leave an organization even when it takes only sessions through its provider.
    "getMyOrganizations",
    // PIPA Article 35 self-service personal data export carries account metadata,
    // consent history, and shared organization/workspace membership names only (zero
    // organization content, matching `getMyOrganizations` and `getMyWorkspaces`).
    "getMyPersonalData",
    "getMyWorkspaces",
    // The PIPA Article 35 archive of the account: what it holds of organizations is read
    // of the workspaces the session is let into (`workspaces_let_in`), which leaves out
    // those of an organization the session does not open.
    "exportMyPersonalData",
    // The account's passkeys are its own, as its password is, and so is the step-up of
    // its session; a session a passkey signs in with is made without the provider, and
    // opens no organization that takes only sessions made through it (`passkeys`).
    "getMyPasskeys",
    "getStepUp",
    "registerPasskey",
    "removePasskey",
    "renamePasskey",
    "startPasskeyRegistration",
    "startPasskeyStepUp",
    "stepUpWithPasskey",
    // The organizations the account administers that wait to be deleted, as
    // `getMyOrganizations` lists them: taking one back asks for a session it opens.
    "getMyOrgDeletions",
    // What the account was told, in every organization its session opens: those of
    // one it does not open are left out of the list and of the count, and are not
    // marked as read
    // (`notifications_isolation::a_session_its_organization_does_not_take_reaches_nothing_it_was_told_there`).
    "getNotifications",
    "getUnreadNotifications",
    "getSharedBlocks",
    "getSharedContainer",
    "getSharedCardPreviews",
    "getSharedCards",
    "getSharedFile",
    "getSharedFileRecord",
    "getSharedJournalEntries",
    "getSharedJournalEntry",
    "getSharedJournalTags",
    "getSharedPage",
    "getSharedPageTree",
    "getSharedTrip",
    "getSharedUnit",
    "getSharedUnitTree",
    // A board's intake form is filled in by anyone with its link, and asks for no
    // session; a token that opens no form answers as nothing (`board_form_submissions`).
    "getPublicForm",
    "submitPublicForm",
    "getPublicBookingPage",
    "claimBookingSlot",
    // A published site is read and found by anybody, with no session; its copy is made
    // in a workspace the session opens, and holds nothing of the people of the site's
    // organization (`public_sites`).
    "clonePublicSite",
    "getPublicSite",
    "getPublicSiteFile",
    "getPublicSitePage",
    "searchPublicSite",
    "getUserSettings",
    "hello",
    // Asking to be told when sign-up opens comes before there is an account.
    "joinWaitlist",
    // Leaving an organization is the account's own, as deleting the account takes it
    // out of one: the session that leaves need not open it.
    "leaveOrganization",
    "listTimeEntries",
    "login",
    // A sign-in with a passkey comes before there is a session, as one with a password.
    "loginWithPasskey",
    "startPasskeyLogin",
    "logout",
    // The server's operator (`users.is_admin` and a recent `confirmPassword`): account
    // metadata, the PIPA registers, SSO recovery, the mail suppression list (digests),
    // the organizations' plans and secret module switches, the sign-up valve, its waitlist
    // and the product feedback, and removing at once one that waits to be deleted, never
    // an organization's content or a personal space.
    "operatorEraseUser",
    "operatorDeleteFeedback",
    "operatorEraseWaitlistEntry",
    "operatorGetOrgEntitlements",
    "operatorGetOrgOpencodeApproval",
    "operatorGetOrgSecretModules",
    "operatorGetPersonalDataPackage",
    "operatorInspectAuditRegister",
    "operatorLiftMailSuppression",
    "operatorListAuditRegister",
    "operatorListDestructionRegister",
    "operatorListFeedback",
    "operatorListMailSuppressions",
    "operatorListPendingOrgDeletions",
    "operatorListPrivilegeRegister",
    "operatorListWaitlist",
    "operatorLookupMailSuppression",
    "operatorOverview",
    "operatorProductStats",
    "operatorPurgeOrganization",
    "operatorQuotePlan",
    "operatorReleaseOrgSso",
    "operatorSearchUsers",
    "operatorSetOrgEntitlements",
    "operatorSetOrgOpencodeApproval",
    "operatorSetOrgSecretModules",
    "operatorSetSignupValve",
    "operatorSetUserSuspension",
    "operatorSuppressMailAddress",
    "operatorUpdatePolicies",
    "operatorVerifyUserEmail",
    "operatorWithdrawOrgOpencodeApproval",
    "patchClientState",
    "patchMe",
    "patchTimeEntry",
    "patchUserSettings",
    "ping",
    // The MCP server takes a personal API token and no session: a session is answered
    // 401 before anything is read. What a token reaches behind the wall is asked as a
    // tool enters its workspace
    // (`api_tokens::an_organization_that_takes_no_password_gives_its_workspaces_to_tokens_while_it_lets`).
    "postMcp",
    // Zotero library sync endpoints take a `library_sync` device token and no session: a
    // browser session is answered 401 before anything is read, and issuing a device token
    // for an SSO-walled organization stays inside the sweep via `createDavToken`.
    "getLibrarySyncCursor",
    "listLibrarySyncWorkspaces",
    "listMyLibraryAnnotations",
    "listSyncedLibraryItems",
    "searchLibrarySyncCards",
    "syncLibraryBatch",
    "previewAccountingExtraction",
    // What a link leads into is shown to whoever holds it, signed in or not.
    "previewInvitation",
    // Marking as read what the account was told, as listing it (`getNotifications`):
    // nothing of an organization the session does not open is marked.
    "readNotification",
    "readNotifications",
    // Sorting the inbox, as marking it read: nothing of an organization the session
    // does not open is marked unread, put away or taken back (the same test).
    "archiveNotification",
    "archiveReadNotifications",
    "unarchiveNotification",
    "unreadNotification",
    "ready",
    // Recording updated terms/privacy/age consent is the account's own (`user_consent_log`).
    "reconsent",
    "register",
    "requestAccountDeletion",
    "requestEmailChange",
    "requestEmailVerification",
    "requestPasswordReset",
    "resendEmailChange",
    "resolveAccountingLineage",
    // Giving an account the address it had back asks for no session: whoever holds the
    // link mailed to that address uses it (`email_revert`).
    "revertEmailChange",
    "revokeApiToken",
    "revokeDavToken",
    // The first password of an account that has none is the account's own, as
    // changing one is.
    "setPassword",
    "startOidcCarryOver",
    "startOidcLogin",
    "stopTimeEntry",
    // Feedback on the product goes to the server's operator, and names nothing of an
    // organization.
    "submitFeedback",
    // The mail providers' events are posted by SNS and a relay, signed, and look at no
    // session: a browser's is not read, and they name no organization.
    "takeSignedMailEvent",
    "takeSnsMailEvent",
    "unlinkIdentity",
];
