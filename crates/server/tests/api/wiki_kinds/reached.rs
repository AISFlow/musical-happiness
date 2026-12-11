//! The table of [`super`]: the kinds every operation that names a container reaches, and
//! the parameters of a path that name one. A wave that adds such an operation adds its
//! row here, beside the rows of its neighbours.

use fvoci_model::{ContainerKind, ContainerKinds};

/// `path` with the parameters of what no test makes, a paper's citation and a board's
/// card template, filled with an identifier that names nothing.
pub(super) fn never_made(path: &str) -> String {
    const NOTHING: &str = "0190c0de-0000-7000-8000-000000000000";
    path.replace("{citationId}", NOTHING)
        .replace("{templateId}", NOTHING)
}

/// The set of container kinds an operation reaches by what it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Reaches(ContainerKinds);

impl Reaches {
    pub(super) const BOARDS: Self = Self(ContainerKinds::BOARDS);
    pub(super) const WIKIS: Self = Self(ContainerKinds::WIKIS);
    pub(super) const DIARIES: Self = Self(ContainerKinds::DIARIES);
    pub(super) const JOURNALS: Self = Self(ContainerKinds::JOURNALS);
    pub(super) const COURSES: Self = Self(ContainerKinds::COURSES);
    pub(super) const TRIPS: Self = Self(ContainerKinds::TRIPS);
    /// Boards, wikis and courses: containers whose blocks (cards, pages, units) take
    /// reactions.
    pub(super) const WITH_BLOCKS: Self = Self(
        ContainerKinds::BOARDS
            .union(ContainerKinds::WIKIS)
            .union(ContainerKinds::COURSES),
    );
    /// Boards, wikis, courses and journals: containers that hold blocks (cards, pages,
    /// units, entries) that are watched, named from a body and copied to a workspace.
    pub(super) const BLOCK_CONTAINERS: Self = Self(
        ContainerKinds::BOARDS
            .union(ContainerKinds::WIKIS)
            .union(ContainerKinds::COURSES)
            .union(ContainerKinds::JOURNALS),
    );
    /// Boards and wikis: whose cards and pages cite papers.
    pub(super) const CITING: Self = Self(ContainerKinds::BOARDS.union(ContainerKinds::WIKIS));
    /// Boards, wikis, courses, journals and trips alike; a diary named there is not there.
    pub(super) const SHARED: Self = Self(ContainerKinds::SHARED);
    /// Boards, wikis, courses, journals and trips alike; a diary named there is not there.
    pub(super) const LINKED: Self = Self(ContainerKinds::LINKED);
    /// Boards, wikis, courses, journals and trips alike; a diary named there is not there.
    pub(super) const COPIED: Self = Self(ContainerKinds::COPIED);
    /// Boards and wikis: what is published as a site.
    pub(super) const PUBLISHED: Self = Self(ContainerKinds::PUBLISHED);
    /// Every kind, diaries included.
    pub(super) const EVERY: Self = Self(ContainerKinds::EVERY);

    /// Whether `kind` is reached by an operation with this set.
    pub(super) fn holds(self, kind: ContainerKind) -> bool {
        self.0.holds(kind)
    }
}

/// Every operation whose path names a board, a wiki, a diary, a course, a trip, a journal,
/// or something that is of one (a block, a file, an upload), and the set of kinds it
/// reaches. What names one in its body or its query is asked in
/// [`super::what_names_a_wiki_in_a_body_or_a_query_is_refused_as_what_names_nothing`].
pub(super) const REACHED: &[(&str, Reaches)] = &[
    // The container itself, in the trash too.
    ("getContainer", Reaches::EVERY),
    ("getMyContainerPermissions", Reaches::EVERY),
    ("patchContainer", Reaches::EVERY),
    ("deleteContainer", Reaches::EVERY),
    ("restoreContainer", Reaches::EVERY),
    ("purgeDeletedContainer", Reaches::EVERY),
    // Who is on it (boards, wikis and courses; diaries have no people).
    ("getMembers", Reaches::SHARED),
    ("addMember", Reaches::SHARED),
    ("updateMember", Reaches::SHARED),
    ("removeMember", Reaches::SHARED),
    ("joinContainer", Reaches::SHARED),
    ("leaveContainer", Reaches::SHARED),
    ("getContainerTeams", Reaches::SHARED),
    ("setContainerTeam", Reaches::SHARED),
    ("removeContainerTeam", Reaches::SHARED),
    // Its sharing: a board's link reads its cards, a wiki's its pages.
    ("getPublicLink", Reaches::LINKED),
    ("setPublicLink", Reaches::LINKED),
    // Its site: a board's or a wiki's (`/s/{slug}`).
    ("getPublicSiteSettings", Reaches::PUBLISHED),
    ("setPublicSiteSettings", Reaches::PUBLISHED),
    ("deletePublicSiteSettings", Reaches::PUBLISHED),
    // Its files.
    ("uploadFile", Reaches::EVERY),
    ("getFile", Reaches::EVERY),
    ("getFileRecord", Reaches::EVERY),
    ("listContainerFiles", Reaches::EVERY),
    ("getFileVersions", Reaches::EVERY),
    ("getFileVersion", Reaches::EVERY),
    ("getFileVersionDiff", Reaches::EVERY),
    ("addFileVersion", Reaches::EVERY),
    ("restoreFileVersion", Reaches::EVERY),
    ("getFileLease", Reaches::EVERY),
    ("holdFileLease", Reaches::EVERY),
    ("releaseFileLease", Reaches::EVERY),
    ("tusHead", Reaches::EVERY),
    ("tusPatch", Reaches::EVERY),
    ("tusTerminate", Reaches::EVERY),
    // Whoever writes a card, a page, a unit or a journal entry watches it, and may stop.
    ("deleteSubscription", Reaches::BLOCK_CONTAINERS),
    // Who may comment answers a card, a page, a unit or a comment with an emoji; a
    // diary's entries are their owner's, and a trip holds no blocks.
    ("addReaction", Reaches::WITH_BLOCKS),
    ("removeReaction", Reaches::WITH_BLOCKS),
    // Who may comment talks over a range of the text of a card, a page or a unit; a
    // diary's entries are their owner's, and a trip holds no blocks.
    ("listInlineCommentThreads", Reaches::WITH_BLOCKS),
    ("createInlineCommentThread", Reaches::WITH_BLOCKS),
    ("createInlineCommentMessage", Reaches::WITH_BLOCKS),
    ("patchInlineCommentMessage", Reaches::WITH_BLOCKS),
    ("deleteInlineCommentMessage", Reaches::WITH_BLOCKS),
    ("resolveInlineCommentThread", Reaches::WITH_BLOCKS),
    ("reopenInlineCommentThread", Reaches::WITH_BLOCKS),
    // The papers a card cites, by the card alone, and those a board's card or a wiki's
    // page cites, by its container; a course, a trip or a diary cites none.
    ("listCardCitations", Reaches::BOARDS),
    ("createCardCitation", Reaches::BOARDS),
    ("deleteCardCitation", Reaches::BOARDS),
    ("listBlockCitations", Reaches::CITING),
    ("createBlockCitation", Reaches::CITING),
    ("deleteBlockCitation", Reaches::CITING),
    // What a page or a card cites in its text, as BibTeX or RIS and for Overleaf.
    ("exportBlockBibliography", Reaches::CITING),
    ("exportBlockOverleaf", Reaches::CITING),
    // Its place in the sidebar.
    ("setContainerCategory", Reaches::EVERY),
    ("putCategoryContainer", Reaches::EVERY),
    ("hideContainer", Reaches::EVERY),
    ("unhideContainer", Reaches::EVERY),
    // A copy of it whole, and its archive, and its Markdown.
    ("duplicateContainer", Reaches::COPIED),
    // A trip is duplicated in its workspace, never copied to another: its plan is not blocks.
    ("copyContainerToWorkspace", Reaches::BLOCK_CONTAINERS),
    ("exportContainerArchive", Reaches::EVERY),
    ("exportContainerMarkdown", Reaches::EVERY),
    // What a board holds.
    ("reorderCardProperties", Reaches::BOARDS),
    ("importSpreadsheetCards", Reaches::BOARDS),
    ("createBoardView", Reaches::BOARDS),
    ("importCanvas", Reaches::BOARDS),
    // Its intake forms.
    ("listBoardForms", Reaches::BOARDS),
    ("createBoardForm", Reaches::BOARDS),
    ("updateBoardForm", Reaches::BOARDS),
    ("deleteBoardForm", Reaches::BOARDS),
    ("rotateBoardFormToken", Reaches::BOARDS),
    // Its automations, what its formulas and rollups compute, and its booking pages.
    ("listBoardAutomations", Reaches::BOARDS),
    ("createBoardAutomation", Reaches::BOARDS),
    ("updateBoardAutomation", Reaches::BOARDS),
    ("deleteBoardAutomation", Reaches::BOARDS),
    ("enableBoardAutomation", Reaches::BOARDS),
    ("disableBoardAutomation", Reaches::BOARDS),
    ("listBoardAutomationRuns", Reaches::BOARDS),
    ("dryRunBoardAutomations", Reaches::BOARDS),
    ("getBoardComputed", Reaches::BOARDS),
    ("previewBoardFormula", Reaches::BOARDS),
    ("createBookingPage", Reaches::BOARDS),
    // Its card templates.
    ("listBoardCardTemplates", Reaches::BOARDS),
    ("createBoardCardTemplate", Reaches::BOARDS),
    ("getBoardCardTemplate", Reaches::BOARDS),
    ("updateBoardCardTemplate", Reaches::BOARDS),
    ("deleteBoardCardTemplate", Reaches::BOARDS),
    ("instantiateBoardCardTemplate", Reaches::BOARDS),
    ("getCardFormConsent", Reaches::BOARDS),
    ("moveBoardView", Reaches::BOARDS),
    ("duplicateBoardView", Reaches::BOARDS),
    ("moveViewCards", Reaches::BOARDS),
    ("createCard", Reaches::BOARDS),
    ("duplicateCard", Reaches::BOARDS),
    ("batchDeleteCards", Reaches::BOARDS),
    ("batchRestoreCards", Reaches::BOARDS),
    ("getCards", Reaches::BOARDS),
    ("getCardByNumber", Reaches::BOARDS),
    ("getCard", Reaches::BOARDS),
    ("patchCard", Reaches::BOARDS),
    ("appendCardMarkdown", Reaches::BOARDS),
    ("listCardFiles", Reaches::BOARDS),
    ("getCardComments", Reaches::BOARDS),
    ("createCardComment", Reaches::BOARDS),
    ("patchCardComment", Reaches::BOARDS),
    ("deleteCardComment", Reaches::BOARDS),
    ("restoreCardComment", Reaches::BOARDS),
    ("getCardCommentVersions", Reaches::BOARDS),
    ("createCardAttachment", Reaches::BOARDS),
    ("getCardAttachments", Reaches::BOARDS),
    ("deleteCardAttachment", Reaches::BOARDS),
    ("restoreCardAttachment", Reaches::BOARDS),
    ("batchPatchCards", Reaches::BOARDS),
    ("aiAutofillBoard", Reaches::BOARDS),
    ("revertCards", Reaches::BOARDS),
    ("getBoardCardPreviews", Reaches::BOARDS),
    ("getBoardViews", Reaches::BOARDS),
    ("getBoardSnapshot", Reaches::BOARDS),
    ("getBoardView", Reaches::BOARDS),
    ("patchBoardView", Reaches::BOARDS),
    ("deleteBoardView", Reaches::BOARDS),
    ("restoreBoardView", Reaches::BOARDS),
    ("exportCanvas", Reaches::BOARDS),
    ("getCardActivity", Reaches::BOARDS),
    ("getCardBodyVersions", Reaches::BOARDS),
    ("getCardBodyVersion", Reaches::BOARDS),
    ("restoreCardBodyVersion", Reaches::BOARDS),
    ("keepCardBodyVersion", Reaches::BOARDS),
    ("getDeletedCards", Reaches::BOARDS),
    // What a wiki holds.
    ("getPageTree", Reaches::WIKIS),
    ("createPage", Reaches::WIKIS),
    ("importPage", Reaches::WIKIS),
    ("getPage", Reaches::WIKIS),
    ("patchPage", Reaches::WIKIS),
    ("deletePage", Reaches::WIKIS),
    ("getPageProperties", Reaches::WIKIS),
    ("putPageProperties", Reaches::WIKIS),
    ("createPageFromStub", Reaches::WIKIS),
    ("exportObsidianVault", Reaches::WIKIS),
    ("getPageComments", Reaches::WIKIS),
    ("createPageComment", Reaches::WIKIS),
    ("patchPageComment", Reaches::WIKIS),
    ("deletePageComment", Reaches::WIKIS),
    ("getPageCommentVersions", Reaches::WIKIS),
    ("restorePageComment", Reaches::WIKIS),
    ("getPageBodyVersions", Reaches::WIKIS),
    ("getPageBodyVersion", Reaches::WIKIS),
    ("restorePageBodyVersion", Reaches::WIKIS),
    ("keepPageBodyVersion", Reaches::WIKIS),
    ("getPageBodyVersionDiff", Reaches::WIKIS),
    ("sealPageBodyVersion", Reaches::WIKIS),
    ("listPageRevisionSeals", Reaches::WIKIS),
    ("verifyPageRevisionSeal", Reaches::WIKIS),
    ("downloadPageRevisionSealReceipt", Reaches::WIKIS),
    ("counterSignPageRevisionSeal", Reaches::WIKIS),
    ("movePage", Reaches::WIKIS),
    ("duplicatePage", Reaches::WIKIS),
    ("getDeletedPages", Reaches::WIKIS),
    ("restorePage", Reaches::WIKIS),
    // What a diary holds.
    ("getDiaryDays", Reaches::DIARIES),
    ("getDiaryRuns", Reaches::DIARIES),
    ("getDiaryEntriesOn", Reaches::DIARIES),
    ("createDiaryEntry", Reaches::DIARIES),
    ("getDiaryEntry", Reaches::DIARIES),
    ("patchDiaryEntry", Reaches::DIARIES),
    ("deleteDiaryEntry", Reaches::DIARIES),
    ("getDeletedDiaryEntries", Reaches::DIARIES),
    ("restoreDiaryEntry", Reaches::DIARIES),
    ("getDiaryEntryBodyVersions", Reaches::DIARIES),
    ("getDiaryEntryBodyVersion", Reaches::DIARIES),
    ("restoreDiaryEntryBodyVersion", Reaches::DIARIES),
    ("keepDiaryEntryBodyVersion", Reaches::DIARIES),
    // What a journal holds.
    ("listJournalEntries", Reaches::JOURNALS),
    ("createJournalEntry", Reaches::JOURNALS),
    ("listJournalTags", Reaches::JOURNALS),
    ("getJournalEntry", Reaches::JOURNALS),
    ("patchJournalEntry", Reaches::JOURNALS),
    ("deleteJournalEntry", Reaches::JOURNALS),
    ("getDeletedJournalEntries", Reaches::JOURNALS),
    ("restoreJournalEntry", Reaches::JOURNALS),
    ("getJournalEntryBodyVersions", Reaches::JOURNALS),
    ("keepJournalEntryBodyVersion", Reaches::JOURNALS),
    ("getJournalEntryBodyVersion", Reaches::JOURNALS),
    ("restoreJournalEntryBodyVersion", Reaches::JOURNALS),
    ("getJournalEntryBodyVersionDiff", Reaches::JOURNALS),
    ("listJournalEntryRevisionSeals", Reaches::JOURNALS),
    ("sealJournalEntryBodyVersion", Reaches::JOURNALS),
    ("verifyJournalEntryRevisionSeal", Reaches::JOURNALS),
    ("counterSignJournalEntryRevisionSeal", Reaches::JOURNALS),
    ("downloadJournalEntryRevisionSealReceipt", Reaches::JOURNALS),
    // What a course holds.
    ("getUnitTree", Reaches::COURSES),
    ("createUnit", Reaches::COURSES),
    ("getUnit", Reaches::COURSES),
    ("patchUnit", Reaches::COURSES),
    ("deleteUnit", Reaches::COURSES),
    ("getUnitComments", Reaches::COURSES),
    ("createUnitComment", Reaches::COURSES),
    ("patchUnitComment", Reaches::COURSES),
    ("deleteUnitComment", Reaches::COURSES),
    ("getUnitCommentVersions", Reaches::COURSES),
    ("restoreUnitComment", Reaches::COURSES),
    ("getUnitBodyVersions", Reaches::COURSES),
    ("getUnitBodyVersion", Reaches::COURSES),
    ("restoreUnitBodyVersion", Reaches::COURSES),
    ("keepUnitBodyVersion", Reaches::COURSES),
    ("moveUnit", Reaches::COURSES),
    ("getDeletedUnits", Reaches::COURSES),
    ("restoreUnit", Reaches::COURSES),
    ("getMyCourseProgress", Reaches::COURSES),
    ("putUnitProgress", Reaches::COURSES),
    ("getCourseProgressSummary", Reaches::COURSES),
    ("listCourseMeetings", Reaches::COURSES),
    ("createCourseMeeting", Reaches::COURSES),
    ("patchCourseMeeting", Reaches::COURSES),
    ("deleteCourseMeeting", Reaches::COURSES),
    ("putMeetingAttendance", Reaches::COURSES),
    ("listCourseExams", Reaches::COURSES),
    ("createCourseExam", Reaches::COURSES),
    ("patchCourseExam", Reaches::COURSES),
    ("deleteCourseExam", Reaches::COURSES),
    ("putMyExamScore", Reaches::COURSES),
    ("deleteMyExamScore", Reaches::COURSES),
    ("publishCourseExamResults", Reaches::COURSES),
    ("unpublishCourseExamResults", Reaches::COURSES),
    ("listMyCourseReviews", Reaches::COURSES),
    ("scheduleUnitReview", Reaches::COURSES),
    ("completeUnitReview", Reaches::COURSES),
    ("deleteUnitReview", Reaches::COURSES),
    ("listMyUnitNotes", Reaches::COURSES),
    ("createUnitNote", Reaches::COURSES),
    ("patchUnitNote", Reaches::COURSES),
    ("deleteUnitNote", Reaches::COURSES),
    ("getCourseSchedule", Reaches::COURSES),
    ("putCourseSchedule", Reaches::COURSES),
    ("deleteCourseSchedule", Reaches::COURSES),
    ("redistributeCourseSchedule", Reaches::COURSES),
    ("redistributeMyCourseSchedule", Reaches::COURSES),
    ("putUnitSchedule", Reaches::COURSES),
    // What a trip holds.
    ("getTrip", Reaches::TRIPS),
    ("putTripSettings", Reaches::TRIPS),
    ("listTripTravelers", Reaches::TRIPS),
    ("createTripTraveler", Reaches::TRIPS),
    ("patchTripTraveler", Reaches::TRIPS),
    ("deleteTripTraveler", Reaches::TRIPS),
    ("createTripNote", Reaches::TRIPS),
    ("getTripNote", Reaches::TRIPS),
    ("patchTripNote", Reaches::TRIPS),
    ("deleteTripNote", Reaches::TRIPS),
    ("getTripNoteComments", Reaches::TRIPS),
    ("createTripNoteComment", Reaches::TRIPS),
    ("patchTripNoteComment", Reaches::TRIPS),
    ("deleteTripNoteComment", Reaches::TRIPS),
    ("restoreTripNoteComment", Reaches::TRIPS),
    ("getTripNoteCommentVersions", Reaches::TRIPS),
    ("getTripNoteBodyVersions", Reaches::TRIPS),
    ("keepTripNoteBodyVersion", Reaches::TRIPS),
    ("getTripNoteBodyVersion", Reaches::TRIPS),
    ("restoreTripNoteBodyVersion", Reaches::TRIPS),
    ("listTripExpenses", Reaches::TRIPS),
    ("createTripExpense", Reaches::TRIPS),
    ("patchTripExpense", Reaches::TRIPS),
    ("deleteTripExpense", Reaches::TRIPS),
    ("getTripSettlement", Reaches::TRIPS),
    ("parseTripLocation", Reaches::TRIPS),
    ("searchTripPlaces", Reaches::TRIPS),
    ("computeTripRoute", Reaches::TRIPS),
    ("getTripStaticMap", Reaches::TRIPS),
    ("exportTripGpx", Reaches::TRIPS),
    ("exportTripGeoJson", Reaches::TRIPS),
    ("exportTripIcs", Reaches::TRIPS),
    ("exportTripXlsx", Reaches::TRIPS),
    ("replaceTripFromXlsx", Reaches::TRIPS),
    // What names a card, a page, a unit or a journal entry from a body.
    ("getReferencesTo", Reaches::BLOCK_CONTAINERS),
    // What mentions one by its name and no reference.
    ("getUnlinkedMentions", Reaches::WITH_BLOCKS),
    ("linkUnlinkedMention", Reaches::WITH_BLOCKS),
    // What the holder of a read token reads.
    ("getSharedContainer", Reaches::LINKED),
    ("getSharedBlocks", Reaches::BOARDS),
    ("getSharedCards", Reaches::BOARDS),
    ("getSharedCardPreviews", Reaches::BOARDS),
    ("getSharedFile", Reaches::LINKED),
    ("getSharedFileRecord", Reaches::LINKED),
    ("getSharedPageTree", Reaches::WIKIS),
    ("getSharedPage", Reaches::WIKIS),
    ("getSharedJournalEntries", Reaches::JOURNALS),
    ("getSharedJournalEntry", Reaches::JOURNALS),
    ("getSharedJournalTags", Reaches::JOURNALS),
    ("getSharedUnitTree", Reaches::COURSES),
    ("getSharedUnit", Reaches::COURSES),
    ("getSharedTrip", Reaches::TRIPS),
];

/// Whether `path` names a container or something that is of one by its parameters.
/// There `{entryId}` is a time entry, or a workspace catalog's entry: no diary entry; a
/// site's pages and files are named by the site, which reaches no other kind.
pub(super) fn names_a_container(path: &str) -> bool {
    let rest = path.strip_prefix("/api/v1").unwrap_or(path);
    let elsewhere = [
        "/users/me/time/",
        "/w/{workspaceId}/catalogs/",
        "/public/sites/",
        // A server signs uploads only to a bucket, and this one keeps its files on its
        // disk: `signed_uploads.rs`, on a bucket, asks who reaches a signed upload.
        "/w/{workspaceId}/signed-uploads/",
    ];
    !elsewhere.iter().any(|prefix| rest.starts_with(prefix))
        && NAMING.iter().any(|parameter| path.contains(parameter))
}

/// The parameters of a path that name a container or something that is of one.
const NAMING: [&str; 21] = [
    "{diaryId}",
    "{journalId}",
    "{entryId}",
    "{courseId}",
    "{unitId}",
    "{meetingId}",
    "{examId}",
    "{reviewId}",
    "{noteId}",
    "{tripId}",
    "{travelerId}",
    "{expenseId}",
    "{containerId}",
    "{boardId}",
    "{wikiId}",
    "{cardId}",
    "{blockId}",
    "{pageId}",
    "{commentId}",
    "{uploadId}",
    "{fileId}",
];
