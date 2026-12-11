//! Operation allowlists and fixed path values for the plain-member boundary sweep.

/// What a plain member who is on the board is answered 404 in the first organization
/// too, for what the sweep names: one board and one card for every operation. Any
/// other 404 fails the test, as an answer of the second organization equal to a
/// wrong first one would hide a lookup in another organization.
pub(super) const NOT_THERE_FOR_A_MEMBER: &[&str] = &[
    // No workspace of an organization has a diary: a diary is of a user's own space.
    "getDiaries",
    "createDiary",
    "importDiaryDayOne",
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
    "deleteOrganization",
    "getOidcProvider",
    "getOrgApiTokens",
    "getOrgAiSettings",
    "getOrgEmbeddings",
    "getOrgGeoSettings",
    "getOrgAudit",
    "exportOrgAudit",
    "getOrgDeletion",
    "getOrgPasskeyPolicy",
    "putOrgPasskeyPolicy",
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
    "putOrgEmbeddings",
    "putOrgGeoSettings",
    "deleteOrgGeoSettings",
    "putOrgRole",
    "removeOrgMember",
    "renameOrgWorkspace",
    "restoreOrgWorkspace",
    "revokeOrgApiToken",
    "startOidcTrial",
    "testOrgAi",
    "testOrgEmbeddings",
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
    // A server that keeps its files on its disk signs no uploads, and the upload named is
    // one sent through TUS.
    "signSignedUpload",
    "commitSignedUpload",
    "cancelSignedUpload",
    // A card template of the board that was never made.
    "getBoardCardTemplate",
    "updateBoardCardTemplate",
    "instantiateBoardCardTemplate",
    // An organization the member administers that waits to be deleted, and a passkey of
    // the member's to step up with: there is neither.
    "cancelOrgDeletion",
    "startPasskeyStepUp",
    "revokeDavToken",
    "getCalendarFeedIcs",
    // An intake form's address the member was never given.
    "getPublicForm",
    "submitPublicForm",
    // A booking page the member does not host, and an address of one never given.
    "updateBookingPage",
    "deleteBookingPage",
    "rotateBookingPageToken",
    "listBookedSlots",
    "cancelBookedSlot",
    "getPublicBookingPage",
    "claimBookingSlot",
    // A site's address the member was never given.
    "clonePublicSite",
    "getPublicSite",
    "getPublicSiteFile",
    "getPublicSitePage",
    "searchPublicSite",
    // A link the member did not make, and the empty body of the sweep.
    "acceptInvitation",
    "revokeInvitation",
    // The board is not in the trash, nor the card, nor its view, nor the wiki's page, nor
    // its comment.
    "restoreContainer",
    "purgeDeletedContainer",
    "restoreBoardView",
    "restorePage",
    "restorePageComment",
    "restoreTripNoteComment",
    "restoreCardComment",
    "restoreUnit",
    "restoreUnitComment",
    "restoreJournalEntry",
    // The member's subscription is to the card, by its own identifier.
    "deleteSubscription",
    // The sweep may take a star off the card before it puts one on.
    "deleteFavorite",
    // No cover blob was uploaded to the card, and the sweep sends JSON rather than multipart.
    "getAppearanceCover",
    // The upload asked of is done with by then, or was never begun in parts.
    "completeUpload",
    "putUploadPart",
    "importArchive",
    "inspectMigration",
    "commitMigration",
    // The member's account waits for no change of its address: the sweep asked for
    // none it could, with its empty body.
    "resendEmailChange",
    // The organization has the accounting data module off, as every organization has
    // until the server's operator turns it on: its routes are none for anybody.
    "getAccountingDataStatus",
    "getAccountingDictionary",
    "previewAccountingExtraction",
    "exportAccountingExtraction",
    "resolveAccountingLineage",
];

/// Read operations a plain member reaches with 200 in their workspace in both organizations.
pub(super) const MEMBER_READ_OPERATIONS: &[&str] = &[
    "getWorkspace",
    "getCategories",
    "getWorkspaceBoards",
    "searchWorkspaceBoards",
    "getContainer",
    "getCards",
    "getBoardSnapshot",
    "getBoardComputed",
    "getCard",
    "getCardByNumber",
    "getWikis",
    "getPageTree",
    "getPage",
    "getCourses",
    "getUnitTree",
    "getUnit",
    "getMyCourseProgress",
    "getCourseProgressSummary",
    "listCourseMeetings",
    "listCourseExams",
    "listMyCourseReviews",
    "listMyUnitNotes",
    "getWorkspaceTodayReviews",
    "listFsrsCards",
    "resolveFsrsCardSource",
    "exportAnkiTsv",
    "listReaderFeeds",
    "listReaderItems",
    "getReaderItem",
    "listRoutines",
    "listRoutineParticipants",
    "getTodayRoutines",
    "getCourseSchedule",
    "getWorkspaceLearningToday",
    "listCatalogs",
    "getCatalog",
    "getCatalogRecap",
    "getWorkspaceCatalogRecap",
    "listCatalogEntries",
    "listWorkspaceCatalogEntries",
    "getCatalogEntry",
    "getCatalogEntryCover",
    "getUnitComments",
    "getUnitCommentVersions",
    "getUnitBodyVersions",
    "getUnitBodyVersion",
    "getPageComments",
    "getPageCommentVersions",
    "getPageBodyVersions",
    "getPageBodyVersion",
    "getCardActivity",
    "getCardBodyVersions",
    "getCardBodyVersion",
    "getFileVersions",
    "getFileVersion",
    "getFileVersionDiff",
    "tusHead",
    "getSharedContainer",
    "getSharedCards",
    "getSharedPageTree",
    "getSharedPage",
    "getSharedUnitTree",
    "getSharedUnit",
    "getTemplates",
    "getWorkspaceUsers",
    "getWorkspaceEntry",
    "resolveReferences",
    "getReferencesTo",
    "searchReferences",
    "getWorkspaceGraph",
    "getMyMemberships",
    "getMyOrganizations",
    "getActiveTimeEntry",
    "listTimeEntries",
    "getAiStatus",
    "listTrips",
    "getTrip",
    "listTripTravelers",
    "listTripExpenses",
    "getTripSettlement",
    "getTripNote",
    "getTripNoteComments",
    "getTripNoteCommentVersions",
    "getTripNoteBodyVersions",
    "getTripNoteBodyVersion",
    "getTripStaticMap",
    "exportTripGpx",
    "exportTripGeoJson",
    "exportTripIcs",
    "exportTripXlsx",
    "downloadTripTemplateXlsx",
    "getSharedTrip",
    "listLibraryItems",
    "getLibraryItemDetail",
    "searchLibraryPapers",
    "downloadLibraryFile",
    "listCardCitations",
    "listBlockCitations",
    "resolveCitekeys",
    "exportBlockOverleaf",
    "listGoals",
    "getGoal",
    "listGoalCheckins",
    "getJournals",
    "listJournalEntries",
    "listJournalTags",
    "getJournalEntry",
    "getJournalEntryBodyVersions",
    "getJournalEntryBodyVersion",
    "getJournalEntryBodyVersionDiff",
    "listJournalEntryRevisionSeals",
    "getSharedJournalEntries",
    "getSharedJournalEntry",
    "getSharedJournalTags",
    "getAppearance",
    "getSyncedBlock",
];

/// Fills the placeholders of `path` that name no fixture with values of their own.
pub(super) fn fill_static_placeholders(path: &str) -> String {
    path.replace("{dayDate}", "2026-07-10")
        .replace("{monthDay}", "02-29")
        .replace("{partNumber}", "1")
        .replace("{version}", "1")
        .replace("{fromVersion}", "1")
        .replace("{toVersion}", "1")
        // The board's card is its first.
        .replace("{number}", "1")
        // A lease never given: its release is the member's answer as an editor's or not.
        .replace("{leaseId}", "a-lease-never-given")
        .replace("{emoji}", "%F0%9F%91%8D")
        // A token never made: taking it back is the member's answer as its owner's or
        // an administrator's.
        .replace("{tokenId}", "a-token-never-made")
        .replace("{token}", "a-token-never-made")
        .replace("{slug}", "a-site-never-made")
        // A passkey never made: the member's own, which they have none of.
        .replace("{passkeyId}", "a-passkey-never-made")
        // The instance's suppression list of outgoing mail, which no member reads.
        .replace("{suppressionId}", "a-suppression-never-made")
        // An endpoint, event, and domain never made: the routes are the administrators'.
        .replace("{webhookId}", "a-webhook-never-made")
        .replace("{eventId}", "an-event-never-made")
        .replace("{domainId}", "a-domain-never-made")
        // A file in the trash, a feedback and a waitlist entry: the operator's and the
        // administrators'.
        .replace("{nodeId}", "a-node-never-made")
        .replace("{feedbackId}", "a-feedback-never-made")
        .replace("{waitlistEntryId}", "a-waitlist-entry-never-made")
        // A booking page and a slot never made: the routes are their host's.
        .replace("{bookingPageId}", "a-page-never-made")
        .replace("{slotId}", "a-slot-never-made")
}

/// Creates an open journal with one entry (two body revisions so version 1 exists) and
/// returns `(journal_id, entry_id)`.
pub(super) async fn journal_with_entry(
    founder: &crate::common::Client,
    at: &str,
    name: &str,
) -> (String, String) {
    let journal = founder
        .post(
            &format!("{at}/journals"),
            &serde_json::json!({"title": format!("{name} journal"), "visibility": "open"}),
        )
        .await
        .value();
    let journal = journal["id"].as_str().expect("journal id").to_owned();
    let entry = founder
        .post(
            &format!("{at}/journals/{journal}/entries"),
            &serde_json::json!({"title": format!("{name} entry"), "tags": ["lab"]}),
        )
        .await
        .value();
    let entry_id = entry["id"].as_str().expect("entry id").to_owned();
    let at_entry = format!("{at}/journals/{journal}/entries/{entry_id}");
    let mut read_at = entry["updatedAt"].clone();
    for text in [format!("{name} v1"), format!("{name} v2")] {
        let written = founder
            .patch(
                &at_entry,
                &serde_json::json!({
                    "readAt": read_at,
                    "body": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]}
                }),
            )
            .await;
        written.check_ok();
        read_at = written.value()["updatedAt"].clone();
    }
    (journal, entry_id)
}
