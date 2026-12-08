//! Which operations of the workspace route inventory (`WORKSPACE_ROUTES`) a guest of
//! the workspace reaches by what they name, and what they are told there about nothing.

use reqwest::StatusCode;
use serde_json::json;

use crate::answer;
use crate::common::ApiResponse;

/// Whether a workspace guest's empty FSRS list or TSV export matches expectations.
pub(super) fn guest_fsrs_empty(
    operation: &str,
    hidden: &ApiResponse,
    absent_status: StatusCode,
) -> Option<bool> {
    if operation == "listFsrsCards" {
        return Some(
            hidden.status == StatusCode::OK
                && answer(hidden).1["cards"] == json!([])
                && absent_status == StatusCode::NOT_FOUND,
        );
    }
    if operation == "exportAnkiTsv" {
        let expected = fvoci_model::fsrs::format_anki_tsv(&[], fvoci_model::fsrs::TsvBom::WithBom);
        return Some(
            hidden.status == StatusCode::OK
                && hidden.body == expected.as_bytes()
                && absent_status == StatusCode::NOT_FOUND,
        );
    }
    if operation == "listLibraryItems" {
        return Some(
            hidden.status == StatusCode::OK
                && answer(hidden).1 == json!({"items": [], "total": 0})
                && absent_status == StatusCode::NOT_FOUND,
        );
    }
    if operation == "searchLibraryPapers" {
        return Some(
            hidden.status == StatusCode::OK
                && answer(hidden).1 == json!({"hits": [], "queryCut": false})
                && absent_status == StatusCode::NOT_FOUND,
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
pub(super) const REACHED_BY_ITEM: &[&str] = &[
    "getReferencesTo",
    "putFavorite",
    "deleteFavorite",
    "createBoard",
    "previewSpreadsheet",
    "importSpreadsheetBoard",
    "importSpreadsheetCards",
    "createWiki",
    "getPageTree",
    "createPage",
    "importPage",
    "getPage",
    "patchPage",
    "deletePage",
    "getPageComments",
    "createPageComment",
    "patchPageComment",
    "deletePageComment",
    "getPageCommentVersions",
    "getPageBodyVersions",
    "getPageBodyVersion",
    "getPageBodyVersionDiff",
    "restorePageBodyVersion",
    "keepPageBodyVersion",
    "listPageRevisionSeals",
    "sealPageBodyVersion",
    "verifyPageRevisionSeal",
    "counterSignPageRevisionSeal",
    "downloadPageRevisionSealReceipt",
    "movePage",
    "duplicatePage",
    "getDeletedPages",
    "restorePage",
    "restorePageComment",
    "createCourse",
    "getUnitTree",
    "createUnit",
    "getUnit",
    "patchUnit",
    "deleteUnit",
    "getUnitComments",
    "createUnitComment",
    "patchUnitComment",
    "deleteUnitComment",
    "getUnitCommentVersions",
    "restoreUnitComment",
    "getUnitBodyVersions",
    "keepUnitBodyVersion",
    "getUnitBodyVersion",
    "restoreUnitBodyVersion",
    "moveUnit",
    "getDeletedUnits",
    "restoreUnit",
    "getMyCourseProgress",
    "putUnitProgress",
    "getCourseProgressSummary",
    "listCourseMeetings",
    "createCourseMeeting",
    "patchCourseMeeting",
    "deleteCourseMeeting",
    "putMeetingAttendance",
    "listCourseExams",
    "createCourseExam",
    "patchCourseExam",
    "deleteCourseExam",
    "putMyExamScore",
    "deleteMyExamScore",
    "publishCourseExamResults",
    "unpublishCourseExamResults",
    "listMyCourseReviews",
    "scheduleUnitReview",
    "completeUnitReview",
    "deleteUnitReview",
    "listMyUnitNotes",
    "createUnitNote",
    "patchUnitNote",
    "deleteUnitNote",
    "createFsrsCard",
    "patchFsrsCard",
    "deleteFsrsCard",
    "reviewFsrsCard",
    "resolveFsrsCardSource",
    "importAnkiTsv",
    "getCourseSchedule",
    "putCourseSchedule",
    "deleteCourseSchedule",
    "redistributeCourseSchedule",
    "redistributeMyCourseSchedule",
    "putUnitSchedule",
    "deleteContainer",
    "getContainer",
    "patchContainer",
    "exportContainerArchive",
    "exportContainerMarkdown",
    "createCard",
    "getCards",
    "getCardByNumber",
    "duplicateContainer",
    "uploadFile",
    "getFile",
    "getFileRecord",
    "getFileVersions",
    "listContainerFiles",
    "addFileVersion",
    "getFileVersion",
    "getFileVersionDiff",
    "restoreFileVersion",
    "getFileLease",
    "holdFileLease",
    "releaseFileLease",
    "joinContainer",
    "leaveContainer",
    "addMember",
    "getMembers",
    "removeMember",
    "updateMember",
    "reorderCardProperties",
    "getPublicLink",
    "setPublicLink",
    "listBoardForms",
    "createBoardForm",
    "updateBoardForm",
    "deleteBoardForm",
    "rotateBoardFormToken",
    "getCardFormConsent",
    "listBoardAutomations",
    "createBoardAutomation",
    "dryRunBoardAutomations",
    "updateBoardAutomation",
    "deleteBoardAutomation",
    "enableBoardAutomation",
    "disableBoardAutomation",
    "listBoardAutomationRuns",
    "getDeletedCards",
    "restoreContainer",
    "tusOptions",
    "tusCreate",
    "getCard",
    "patchCard",
    "getCardActivity",
    "getCardBodyVersions",
    "getCardBodyVersion",
    "restoreCardBodyVersion",
    "keepCardBodyVersion",
    "createSubscription",
    "deleteSubscription",
    "getSubscriptions",
    "tusTerminate",
    "tusHead",
    "tusPatch",
    "getWorkspaceUser",
    "getMyContainerPermissions",
    "copyContainerToWorkspace",
    "duplicateCard",
    "batchDeleteCards",
    "batchRestoreCards",
    "createBoardView",
    "moveBoardView",
    "duplicateBoardView",
    "moveViewCards",
    "getCardComments",
    "createCardComment",
    "patchCardComment",
    "deleteCardComment",
    "restoreCardComment",
    "getCardCommentVersions",
    "addReaction",
    "removeReaction",
    "createCardAttachment",
    "getCardAttachments",
    "deleteCardAttachment",
    "restoreCardAttachment",
    "batchPatchCards",
    "revertCards",
    "getBoardCardPreviews",
    "getBoardViews",
    "getBoardSnapshot",
    "getBoardView",
    "patchBoardView",
    "deleteBoardView",
    "restoreBoardView",
    "listCardFiles",
    "appendCardMarkdown",
    "createTrip",
    "importTripXlsx",
    "getTrip",
    "putTripSettings",
    "listTripTravelers",
    "createTripTraveler",
    "patchTripTraveler",
    "deleteTripTraveler",
    "listTripStops",
    "createTripStop",
    "patchTripStop",
    "deleteTripStop",
    "shiftTripDay",
    "demoteTripStop",
    "listTripWishlist",
    "createTripWishlistItem",
    "patchTripWishlistItem",
    "deleteTripWishlistItem",
    "promoteTripWishlistItem",
    "listTripBookings",
    "createTripBooking",
    "patchTripBooking",
    "deleteTripBooking",
    "listTripExpenses",
    "createTripExpense",
    "patchTripExpense",
    "deleteTripExpense",
    "getTripSettlement",
    "listTripTasks",
    "createTripTask",
    "patchTripTask",
    "deleteTripTask",
    "listTripPackingItems",
    "createTripPackingItem",
    "patchTripPackingItem",
    "deleteTripPackingItem",
    "listTripContacts",
    "createTripContact",
    "patchTripContact",
    "deleteTripContact",
    "parseTripLocation",
    "searchTripPlaces",
    "computeTripRoute",
    "getTripStaticMap",
    "exportTripGpx",
    "exportTripGeoJson",
    "exportTripIcs",
    "getLibraryItemDetail",
    "batchUpdateLibraryVisibility",
    "readLibraryPages",
    "downloadLibraryFile",
    "ingestPaperIdentifier",
    "importBibliography",
    "listPaperBacklinks",
    "listCardCitations",
    "createCardCitation",
    "deleteCardCitation",
    "listBlockCitations",
    "createBlockCitation",
    "deleteBlockCitation",
];

const LIBRARY_ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/library/items", "listLibraryItems"),
    ("GET", "/library/items/{itemKey}", "getLibraryItemDetail"),
    (
        "POST",
        "/library/visibility",
        "batchUpdateLibraryVisibility",
    ),
    ("GET", "/library/search?q=secret", "searchLibraryPapers"),
    ("GET", "/library/pages", "readLibraryPages"),
    ("GET", "/library/files/{davNodeId}", "downloadLibraryFile"),
    (
        "POST",
        "/library/ingest/identifier",
        "ingestPaperIdentifier",
    ),
    ("POST", "/library/import/bibliography", "importBibliography"),
    ("GET", "/library/backlinks", "listPaperBacklinks"),
    ("GET", "/cards/{cardId}/citations", "listCardCitations"),
    ("POST", "/cards/{cardId}/citations", "createCardCitation"),
    (
        "DELETE",
        "/cards/{cardId}/citations/{citationId}",
        "deleteCardCitation",
    ),
    (
        "GET",
        "/containers/{containerId}/blocks/{blockId}/citations",
        "listBlockCitations",
    ),
    (
        "POST",
        "/containers/{containerId}/blocks/{blockId}/citations",
        "createBlockCitation",
    ),
    (
        "DELETE",
        "/containers/{containerId}/blocks/{blockId}/citations/{citationId}",
        "deleteBlockCitation",
    ),
];

const ALL_ROUTES_LEN: usize = super::inventory::BASE_ROUTES.len() + LIBRARY_ROUTES.len();

const fn all_workspace_routes() -> [(&'static str, &'static str, &'static str); ALL_ROUTES_LEN] {
    let base = super::inventory::BASE_ROUTES;
    let mut out = [("", "", ""); ALL_ROUTES_LEN];
    let mut i = 0;
    while i < base.len() {
        out[i] = base[i];
        i += 1;
    }
    let mut j = 0;
    while j < LIBRARY_ROUTES.len() {
        out[i + j] = LIBRARY_ROUTES[j];
        j += 1;
    }
    out
}

const ALL_WORKSPACE_ROUTES: [(&str, &str, &str); ALL_ROUTES_LEN] = all_workspace_routes();

/// Every operation under `/w/{workspaceId}`, combining `inventory::BASE_ROUTES` and library routes.
pub(in super::super) const WORKSPACE_ROUTES: &[(&str, &str, &str)] = &ALL_WORKSPACE_ROUTES;
