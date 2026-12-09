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
    // An organization the member administers that waits to be deleted, and a passkey of
    // the member's to step up with: there is neither.
    "cancelOrgDeletion",
    "startPasskeyStepUp",
    "revokeDavToken",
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
    "restoreTripNoteComment",
    "restoreCardComment",
    "restoreUnit",
    "restoreUnitComment",
    "restoreJournalEntry",
    // The member's subscription is to the card, by its own identifier.
    "deleteSubscription",
    // The sweep may take a star off the card before it puts one on.
    "deleteFavorite",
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
];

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
