//! Which operations of the workspace route inventory (`WORKSPACE_ROUTES`) a guest of
//! the workspace reaches by what they name, and what they are told there about nothing.

use std::sync::LazyLock;

use reqwest::StatusCode;
use serde_json::json;

use crate::answer;
use crate::common::ApiResponse;

/// Special-case checks for workspace routes whose parity is not a 404:
/// - `searchLibrarySyncCards` authenticates solely with a `library_sync` device token and
///   refuses every browser session identically with `401 Unauthorized`.
/// - For a workspace guest, the empty FSRS list or TSV export, and the notes a question
///   finds in the wikis the guest reads, none here.
pub(super) fn special_route_check(
    operation: &str,
    asker: super::Asker,
    hidden: &ApiResponse,
    absent: &ApiResponse,
) -> Option<bool> {
    if operation == "searchLibrarySyncCards" {
        return Some(answer(hidden) == answer(absent) && hidden.status == StatusCode::UNAUTHORIZED);
    }
    if asker != super::Asker::Guest {
        return None;
    }
    if operation == "queryNotes" {
        return Some(
            hidden.status == StatusCode::OK
                && answer(hidden).1 == json!({"notes": [], "truncated": false})
                && absent.status == StatusCode::NOT_FOUND,
        );
    }
    if operation == "listFsrsCards" {
        return Some(
            hidden.status == StatusCode::OK
                && answer(hidden).1["cards"] == json!([])
                && absent.status == StatusCode::NOT_FOUND,
        );
    }
    if operation == "exportAnkiTsv" {
        let expected = fvoci_model::fsrs::format_anki_tsv(&[], fvoci_model::fsrs::TsvBom::WithBom);
        return Some(
            hidden.status == StatusCode::OK
                && hidden.body == expected.as_bytes()
                && absent.status == StatusCode::NOT_FOUND,
        );
    }
    None
}

/// What a guest of the workspace is told by an operation of `REACHED_BY_ITEM` about
/// nothing: the body is refused, the operation, or what the path names.
pub(super) const REFUSED_IN_REACH: [StatusCode; 4] = [
    StatusCode::BAD_REQUEST,
    StatusCode::FORBIDDEN,
    StatusCode::NOT_FOUND,
    StatusCode::PRECONDITION_FAILED,
];

/// The operations of `WORKSPACE_ROUTES` that a guest of the workspace reaches by what
/// they name, as a member does: for the guest the workspace is there, and what is refused
/// is what the path names (a board, a card, an upload, a user), or the operation.
pub(super) static REACHED_BY_ITEM: LazyLock<Vec<&str>> =
    LazyLock::new(|| REACHED.split_whitespace().collect());
const REACHED: &str = "
    getReferencesTo createSyncedBlock getSyncedBlock updateSyncedBlock deleteSyncedBlock
    putFavorite deleteFavorite createBoard previewSpreadsheet importSpreadsheetBoard
    importSpreadsheetCards createWiki getPageTree createPage importPage getPage patchPage
    deletePage getPageProperties putPageProperties createPageFromStub exportObsidianVault
    getUnlinkedMentions linkUnlinkedMention exportCanvas importCanvas getPageComments
    createPageComment patchPageComment deletePageComment getPageCommentVersions
    getPageBodyVersions getPageBodyVersion getPageBodyVersionDiff restorePageBodyVersion
    keepPageBodyVersion listPageRevisionSeals sealPageBodyVersion verifyPageRevisionSeal
    counterSignPageRevisionSeal downloadPageRevisionSealReceipt movePage duplicatePage
    getDeletedPages restorePage restorePageComment createCourse getUnitTree createUnit getUnit
    patchUnit deleteUnit getUnitComments createUnitComment patchUnitComment deleteUnitComment
    getUnitCommentVersions restoreUnitComment getUnitBodyVersions keepUnitBodyVersion
    getUnitBodyVersion restoreUnitBodyVersion moveUnit getDeletedUnits restoreUnit
    getMyCourseProgress putUnitProgress getCourseProgressSummary listCourseMeetings
    createCourseMeeting patchCourseMeeting deleteCourseMeeting putMeetingAttendance
    listCourseExams createCourseExam patchCourseExam deleteCourseExam putMyExamScore
    deleteMyExamScore publishCourseExamResults unpublishCourseExamResults listMyCourseReviews
    scheduleUnitReview completeUnitReview deleteUnitReview listMyUnitNotes createUnitNote
    patchUnitNote deleteUnitNote createFsrsCard patchFsrsCard deleteFsrsCard reviewFsrsCard
    resolveFsrsCardSource importAnkiTsv getCourseSchedule putCourseSchedule deleteCourseSchedule
    redistributeCourseSchedule redistributeMyCourseSchedule putUnitSchedule deleteContainer
    getContainer patchContainer exportContainerArchive exportContainerMarkdown createCard
    getCards getCardByNumber listBoardCardTemplates createBoardCardTemplate
    updateBoardCardTemplate deleteBoardCardTemplate instantiateBoardCardTemplate
    duplicateContainer uploadFile getFile getFileRecord getFileVersions listContainerFiles
    addFileVersion getFileVersion getFileVersionDiff restoreFileVersion getFileLease
    holdFileLease releaseFileLease joinContainer leaveContainer addMember getMembers
    removeMember updateMember reorderCardProperties getPublicLink setPublicLink
    getPublicSiteSettings setPublicSiteSettings deletePublicSiteSettings listBoardForms
    createBoardForm updateBoardForm deleteBoardForm rotateBoardFormToken getCardFormConsent
    listBoardAutomations createBoardAutomation dryRunBoardAutomations updateBoardAutomation
    deleteBoardAutomation enableBoardAutomation disableBoardAutomation listBoardAutomationRuns
    getDeletedCards restoreContainer tusOptions tusCreate getCard patchCard getCardActivity
    getCardBodyVersions getCardBodyVersion restoreCardBodyVersion keepCardBodyVersion
    createSubscription deleteSubscription getSubscriptions tusTerminate tusHead tusPatch
    openSignedUpload signSignedUpload commitSignedUpload cancelSignedUpload getWorkspaceUser
    getMyContainerPermissions copyContainerToWorkspace duplicateCard batchDeleteCards
    batchRestoreCards createBoardView moveBoardView duplicateBoardView moveViewCards
    getCardComments createCardComment patchCardComment deleteCardComment restoreCardComment
    getCardCommentVersions addReaction removeReaction createCardAttachment getCardAttachments
    deleteCardAttachment restoreCardAttachment batchPatchCards revertCards getBoardCardPreviews
    getBoardViews getBoardSnapshot getBoardComputed previewBoardFormula getBoardView
    patchBoardView deleteBoardView restoreBoardView listCardFiles appendCardMarkdown createTrip
    importTripXlsx downloadTripTemplateXlsx getTrip putTripSettings createTripTraveler
    patchTripTraveler deleteTripTraveler createTripNote getTripNote patchTripNote deleteTripNote
    getTripNoteComments createTripNoteComment patchTripNoteComment deleteTripNoteComment
    restoreTripNoteComment getTripNoteCommentVersions getTripNoteBodyVersions
    keepTripNoteBodyVersion getTripNoteBodyVersion restoreTripNoteBodyVersion createTripExpense
    patchTripExpense deleteTripExpense parseTripLocation searchTripPlaces computeTripRoute
    getTripStaticMap exportTripGpx exportTripGeoJson exportTripIcs listInlineCommentThreads
    createInlineCommentThread createInlineCommentMessage patchInlineCommentMessage
    deleteInlineCommentMessage resolveInlineCommentThread reopenInlineCommentThread
    createJournal listJournalEntries createJournalEntry listJournalTags getJournalEntry
    patchJournalEntry deleteJournalEntry getDeletedJournalEntries restoreJournalEntry
    getJournalEntryBodyVersions keepJournalEntryBodyVersion getJournalEntryBodyVersion
    restoreJournalEntryBodyVersion getJournalEntryBodyVersionDiff listJournalEntryRevisionSeals
    sealJournalEntryBodyVersion verifyJournalEntryRevisionSeal
    counterSignJournalEntryRevisionSeal downloadJournalEntryRevisionSealReceipt exportTripXlsx
    replaceTripFromXlsx listCardCitations createCardCitation deleteCardCitation
    listBlockCitations createBlockCitation deleteBlockCitation getAppearance putAppearance
    deleteAppearance getAppearanceCover uploadAppearanceCover unfurlBookmark
";

/// The paper library and citation operations under `/w/{workspaceId}`.
pub(super) const LIBRARY_ROUTES: &str = "
    GET /library/items listLibraryItems
    GET /library/items/{itemKey} getLibraryItemDetail
    POST /library/visibility batchUpdateLibraryVisibility
    GET /library/search?q=secret searchLibraryPapers
    GET /library/pages readLibraryPages
    GET /library/similar listSimilarLibraryPapers
    GET /library/files/{davNodeId} downloadLibraryFile
    POST /library/ingest/identifier ingestPaperIdentifier
    POST /library/import/bibliography importBibliography
    GET /library/backlinks listPaperBacklinks
    GET /cards/{cardId}/citations listCardCitations
    POST /cards/{cardId}/citations createCardCitation
    DELETE /cards/{cardId}/citations/{citationId} deleteCardCitation
    GET /containers/{containerId}/blocks/{blockId}/citations listBlockCitations
    POST /containers/{containerId}/blocks/{blockId}/citations createBlockCitation
    DELETE /containers/{containerId}/blocks/{blockId}/citations/{citationId} deleteBlockCitation
    GET /library/sync/cards searchLibrarySyncCards
    GET /library/annotations listWorkspaceLibraryAnnotations
    GET /library/citekeys?keys=kim2026parity resolveCitekeys
    GET /library/export?format=bibtex exportLibraryBibliography
    GET /containers/{containerId}/blocks/{blockId}/bibliography?format=ris exportBlockBibliography
    GET /containers/{containerId}/blocks/{blockId}/overleaf exportBlockOverleaf
";
