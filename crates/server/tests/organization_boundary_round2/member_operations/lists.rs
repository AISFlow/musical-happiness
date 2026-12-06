//! Operation allowlists for the plain-member boundary sweep.

/// What a plain member who is on the board is answered 404 in the first organization
/// too, for what the sweep names: one board and one card for every operation. Any
/// other 404 fails the test, as an answer of the second organization equal to a
/// wrong first one would hide a lookup in another organization.
pub(super) const NOT_THERE_FOR_A_MEMBER: &[&str] = &[
    // No workspace of an organization has a diary: a diary is of a user's own space.
    "getDiaries",
    "createDiary",
    "getDiaryDays",
    "getDiaryRuns",
    "getDiaryEntriesOn",
    "createDiaryEntry",
    "getDiaryEntry",
    "patchDiaryEntry",
    "deleteDiaryEntry",
    "getDeletedDiaryEntries",
    "restoreDiaryEntry",
    "getDiaryEntryBodyVersions",
    "keepDiaryEntryBodyVersion",
    "getDiaryEntryBodyVersion",
    "restoreDiaryEntryBodyVersion",
    // The organization's own routes are its administrators'.
    "createOrgVerifiedDomain",
    "createOrgWorkspace",
    "deleteOidcFormerProvider",
    "deleteOidcPending",
    "deleteOidcProvider",
    "deleteOrgVerifiedDomain",
    "deleteOrgWorkspace",
    "getOidcProvider",
    "getOrgApiTokens",
    "getOrgAiSettings",
    "getOrgGeoSettings",
    "getOrgAudit",
    "exportOrgAudit",
    "getOrgMembers",
    "getOrgUsage",
    "requestEduVerification",
    "getOrgWorkspaces",
    "getOrganization",
    "joinOrgWorkspace",
    "leaveOrgWorkspace",
    "listOrgVerifiedDomains",
    "patchOrganization",
    "putOidcProvider",
    "putOrgAiSettings",
    "putOrgGeoSettings",
    "deleteOrgGeoSettings",
    "putOrgRole",
    "removeOrgMember",
    "renameOrgWorkspace",
    "restoreOrgWorkspace",
    "revokeOrgApiToken",
    "startOidcTrial",
    "testOrgAi",
    "verifyOrgVerifiedDomain",
    "createWebhook",
    "deleteWebhook",
    "getWebhook",
    "listWebhookDeliveries",
    "listWebhooks",
    "patchWebhook",
    "redeliverWebhook",
    "rotateWebhookSecret",
    "testWebhook",
    // A token the member never made.
    "revokeApiToken",
    "getCalendarFeedIcs",
    // An intake form's address the member was never given.
    "getPublicForm",
    "submitPublicForm",
    // A link the member did not make, and the empty body of the sweep.
    "acceptInvitation",
    "revokeInvitation",
    // The board is not in the trash, nor the card, nor its view, nor the wiki's page, nor
    // its comment.
    "restoreContainer",
    "restoreBoardView",
    "restorePage",
    "restorePageComment",
    "restoreCardComment",
    "restoreUnit",
    "restoreUnitComment",
    // The member's subscription is to the card, by its own identifier.
    "deleteSubscription",
    // The sweep may take a star off the card before it puts one on.
    "deleteFavorite",
    // The upload asked of is done with by then, or was never begun in parts.
    "completeUpload",
    "putUploadPart",
    "importArchive",
    // The member's account waits for no change of its address: the sweep asked for
    // none it could, with its empty body.
    "resendEmailChange",
];
