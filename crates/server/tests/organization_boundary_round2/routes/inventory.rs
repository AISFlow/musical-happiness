//! Inventory of every operation under `/w/{workspaceId}`.

#[path = "inventory_trips.rs"]
mod trips;

type RouteEntry = (&'static str, &'static str, &'static str);

const fn concat_routes<const N: usize>(a: &[RouteEntry], b: &[RouteEntry]) -> [RouteEntry; N] {
    let mut out = [("", "", ""); N];
    let mut i = 0;
    while i < a.len() {
        out[i] = a[i];
        i += 1;
    }
    let mut j = 0;
    while j < b.len() {
        out[a.len() + j] = b[j];
        j += 1;
    }
    out
}

const TOTAL_ROUTES: usize = CORE_ROUTES.len() + trips::TRIP_ROUTES.len();
static ALL_ROUTES: [RouteEntry; TOTAL_ROUTES] = concat_routes(CORE_ROUTES, trips::TRIP_ROUTES);

// The paths of a catalog's entries, of one entry and of its cover.
const CATALOG_ENTRIES: &str = "/catalogs/{catalogId}/entries";
const CATALOG_ENTRY: &str = "/catalogs/{catalogId}/entries/{entryId}";
const CATALOG_COVER: &str = "/catalogs/{catalogId}/entries/{entryId}/cover";
const UNIT_NOTES: &str = "/courses/{courseId}/units/{unitId}/notes";
const COURSE_NOTE: &str = "/courses/{courseId}/notes/{noteId}";
const FSRS_CARD: &str = "/learning/fsrs/cards/{fsrsCardId}";

// Method, path suffix, operation ID: every operation under `/w/{workspaceId}`, also
// compared against the published contract. A parameter of the path is filled in with an
// identifier of nothing; `{partNumber}` with 1, `{emoji}` with 👍.
pub(in super::super) const WORKSPACE_ROUTES: &[RouteEntry] = &ALL_ROUTES;

const CORE_ROUTES: &[RouteEntry] = &[
    ("GET", "", "getWorkspace"),
    (
        "GET",
        "/containers/{containerId}/teams",
        "getContainerTeams",
    ),
    (
        "PUT",
        "/containers/{containerId}/teams/{teamId}",
        "setContainerTeam",
    ),
    (
        "DELETE",
        "/containers/{containerId}/teams/{teamId}",
        "removeContainerTeam",
    ),
    ("GET", "/teams", "getTeams"),
    ("POST", "/teams", "createTeam"),
    ("GET", "/teams/{teamId}", "getTeam"),
    ("PUT", "/teams/{teamId}", "renameTeam"),
    ("DELETE", "/teams/{teamId}", "deleteTeam"),
    ("PUT", "/teams/{teamId}/members/{userId}", "addTeamMember"),
    (
        "DELETE",
        "/teams/{teamId}/members/{userId}",
        "removeTeamMember",
    ),
    ("GET", "/archive/export", "exportWorkspaceArchive"),
    ("POST", "/archive/import", "importArchive"),
    ("GET", "/audit", "getWorkspaceAudit"),
    ("POST", "/boards", "createBoard"),
    ("POST", "/boards/preview-spreadsheet", "previewSpreadsheet"),
    (
        "POST",
        "/boards/import-spreadsheet",
        "importSpreadsheetBoard",
    ),
    (
        "POST",
        "/boards/{boardId}/import-spreadsheet",
        "importSpreadsheetCards",
    ),
    ("GET", "/boards", "getWorkspaceBoards"),
    ("GET", "/containers", "listWorkspaceContainers"),
    ("GET", "/overview", "getWorkspaceOverview"),
    ("GET", "/entry", "getWorkspaceEntry"),
    ("GET", "/ai", "getAiStatus"),
    ("POST", "/ai/assist", "aiAssist"),
    (
        "GET",
        "/containers/{containerId}/files",
        "listContainerFiles",
    ),
    (
        "POST",
        "/cards/{cardId}/body/markdown",
        "appendCardMarkdown",
    ),
    (
        "GET",
        "/boards/{boardId}/cards/{cardId}/files",
        "listCardFiles",
    ),
    ("GET", "/boards/search?q=secret", "searchWorkspaceBoards"),
    ("GET", "/search?q=secret", "searchWorkspaceContent"),
    ("DELETE", "/containers/{containerId}", "deleteContainer"),
    ("GET", "/containers/{containerId}", "getContainer"),
    ("PATCH", "/containers/{containerId}", "patchContainer"),
    (
        "GET",
        "/containers/{containerId}/archive/export",
        "exportContainerArchive",
    ),
    (
        "GET",
        "/containers/{containerId}/markdown/export",
        "exportContainerMarkdown",
    ),
    ("POST", "/boards/{boardId}/cards", "createCard"),
    ("GET", "/boards/{boardId}/cards", "getCards"),
    (
        "GET",
        "/boards/{boardId}/cards/by-number/{number}",
        "getCardByNumber",
    ),
    (
        "POST",
        "/containers/{containerId}/duplicate",
        "duplicateContainer",
    ),
    (
        "PUT",
        "/containers/{containerId}/blocks/{blockId}/reactions/{emoji}",
        "addReaction",
    ),
    (
        "DELETE",
        "/containers/{containerId}/blocks/{blockId}/reactions/{emoji}",
        "removeReaction",
    ),
    ("POST", "/containers/{containerId}/files", "uploadFile"),
    ("GET", "/containers/{containerId}/files/{fileId}", "getFile"),
    (
        "GET",
        "/containers/{containerId}/files/{fileId}/info",
        "getFileRecord",
    ),
    (
        "GET",
        "/containers/{containerId}/files/{fileId}/versions",
        "getFileVersions",
    ),
    (
        "POST",
        "/containers/{containerId}/files/{fileId}/versions",
        "addFileVersion",
    ),
    (
        "GET",
        "/containers/{containerId}/files/{fileId}/versions/{version}",
        "getFileVersion",
    ),
    (
        "GET",
        "/containers/{containerId}/files/{fileId}/versions/{fromVersion}/diff/{toVersion}",
        "getFileVersionDiff",
    ),
    (
        "POST",
        "/containers/{containerId}/files/{fileId}/versions/{version}/restore",
        "restoreFileVersion",
    ),
    (
        "GET",
        "/containers/{containerId}/files/{fileId}/lease",
        "getFileLease",
    ),
    (
        "PUT",
        "/containers/{containerId}/files/{fileId}/lease",
        "holdFileLease",
    ),
    (
        "DELETE",
        "/containers/{containerId}/files/{fileId}/lease/{leaseId}",
        "releaseFileLease",
    ),
    ("POST", "/containers/{containerId}/join", "joinContainer"),
    ("POST", "/containers/{containerId}/leave", "leaveContainer"),
    ("POST", "/containers/{containerId}/members", "addMember"),
    ("GET", "/containers/{containerId}/members", "getMembers"),
    (
        "DELETE",
        "/containers/{containerId}/members/{userId}",
        "removeMember",
    ),
    (
        "PUT",
        "/containers/{containerId}/members/{userId}",
        "updateMember",
    ),
    (
        "PUT",
        "/boards/{boardId}/property-order",
        "reorderCardProperties",
    ),
    (
        "GET",
        "/containers/{containerId}/public-link",
        "getPublicLink",
    ),
    (
        "POST",
        "/containers/{containerId}/public-link",
        "setPublicLink",
    ),
    ("GET", "/boards/{boardId}/trash/cards", "getDeletedCards"),
    (
        "POST",
        "/containers/{containerId}/restore",
        "restoreContainer",
    ),
    ("GET", "/cards/{cardId}", "getCard"),
    ("PATCH", "/cards/{cardId}", "patchCard"),
    ("GET", "/cards/{cardId}/activity", "getCardActivity"),
    (
        "GET",
        "/cards/{cardId}/body-versions",
        "getCardBodyVersions",
    ),
    (
        "POST",
        "/cards/{cardId}/body-versions",
        "keepCardBodyVersion",
    ),
    (
        "GET",
        "/cards/{cardId}/body-versions/{version}",
        "getCardBodyVersion",
    ),
    (
        "POST",
        "/cards/{cardId}/body-versions/{version}/restore",
        "restoreCardBodyVersion",
    ),
    // A person's stars in the workspace: theirs alone, of what they read there.
    ("GET", "/favorites", "getFavorites"),
    ("PUT", "/favorites/{targetId}", "putFavorite"),
    ("DELETE", "/favorites/{targetId}", "deleteFavorite"),
    ("PUT", "/favorite-order", "reorderFavorites"),
    ("POST", "/categories", "createCategory"),
    ("GET", "/categories", "getCategories"),
    ("DELETE", "/categories/{categoryId}", "deleteCategory"),
    ("PUT", "/categories/{categoryId}", "updateCategory"),
    (
        "PUT",
        "/categories/{categoryId}/container-order",
        "reorderCategoryContainers",
    ),
    (
        "POST",
        "/categories/{categoryId}/containers/{containerId}",
        "setContainerCategory",
    ),
    (
        "PUT",
        "/categories/{categoryId}/containers/{containerId}/hide",
        "hideContainer",
    ),
    (
        "PUT",
        "/categories/{categoryId}/containers/{containerId}/unhide",
        "unhideContainer",
    ),
    ("PUT", "/category-order", "reorderCategories"),
    ("GET", "/members", "getWorkspaceMembers"),
    ("PUT", "/members/{user}", "setWorkspaceRole"),
    ("DELETE", "/members/{user}", "removeWorkspaceMember"),
    ("POST", "/onboard", "onboard"),
    ("POST", "/references/resolve", "resolveReferences"),
    ("GET", "/references/search?q=secret", "searchReferences"),
    ("GET", "/references/to/{blockId}", "getReferencesTo"),
    ("GET", "/graph", "getWorkspaceGraph"),
    ("PUT", "/guest-invitations", "setGuestInvitations"),
    ("GET", "/invitations", "getInvitations"),
    ("POST", "/invitations", "createInvitation"),
    ("POST", "/invitations/mail", "emailInvitation"),
    ("DELETE", "/invitations/{invitation}", "revokeInvitation"),
    ("POST", "/subscriptions", "createSubscription"),
    (
        "DELETE",
        "/subscriptions/{blockId}/{userId}",
        "deleteSubscription",
    ),
    ("GET", "/subscriptions/{userId}", "getSubscriptions"),
    ("GET", "/templates", "getTemplates"),
    ("POST", "/starter-templates", "createStarterTemplate"),
    ("GET", "/trash/containers", "getDeletedContainers"),
    ("DELETE", "/trash", "emptyWorkspaceTrash"),
    (
        "DELETE",
        "/trash/containers/{containerId}",
        "purgeDeletedContainer",
    ),
    ("GET", "/trash/files", "getDeletedDavNodes"),
    (
        "POST",
        "/trash/files/{nodeId}/restore",
        "restoreDeletedDavNode",
    ),
    ("DELETE", "/trash/files/{nodeId}", "purgeDeletedDavNode"),
    ("OPTIONS", "/uploads", "tusOptions"),
    ("POST", "/uploads", "tusCreate"),
    ("DELETE", "/uploads/{uploadId}", "tusTerminate"),
    ("HEAD", "/uploads/{uploadId}", "tusHead"),
    ("PATCH", "/uploads/{uploadId}", "tusPatch"),
    ("GET", "/users", "getWorkspaceUsers"),
    ("POST", "/users", "getWorkspaceUsersById"),
    ("GET", "/users/{userId}", "getWorkspaceUser"),
    ("GET", "/wikis", "getWikis"),
    ("POST", "/wikis", "createWiki"),
    ("GET", "/wikis/{wikiId}/pages", "getPageTree"),
    ("POST", "/wikis/{wikiId}/pages", "createPage"),
    ("POST", "/wikis/{wikiId}/pages/import", "importPage"),
    ("GET", "/wikis/{wikiId}/pages/{pageId}", "getPage"),
    ("PATCH", "/wikis/{wikiId}/pages/{pageId}", "patchPage"),
    ("DELETE", "/wikis/{wikiId}/pages/{pageId}", "deletePage"),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/comments",
        "getPageComments",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/comments",
        "createPageComment",
    ),
    (
        "PATCH",
        "/wikis/{wikiId}/pages/{pageId}/comments/{commentId}",
        "patchPageComment",
    ),
    (
        "DELETE",
        "/wikis/{wikiId}/pages/{pageId}/comments/{commentId}",
        "deletePageComment",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/comments/{commentId}/versions",
        "getPageCommentVersions",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/body-versions",
        "getPageBodyVersions",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/body-versions",
        "keepPageBodyVersion",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}",
        "getPageBodyVersion",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/restore",
        "restorePageBodyVersion",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{fromVersion}/diff/{toVersion}",
        "getPageBodyVersionDiff",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/seals",
        "listPageRevisionSeals",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal",
        "sealPageBodyVersion",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/verify",
        "verifyPageRevisionSeal",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/sign-off",
        "counterSignPageRevisionSeal",
    ),
    (
        "GET",
        "/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/receipt",
        "downloadPageRevisionSealReceipt",
    ),
    ("POST", "/wikis/{wikiId}/pages/{pageId}/move", "movePage"),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/duplicate",
        "duplicatePage",
    ),
    ("GET", "/wikis/{wikiId}/trash/pages", "getDeletedPages"),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/restore",
        "restorePage",
    ),
    (
        "POST",
        "/wikis/{wikiId}/pages/{pageId}/comments/{commentId}/restore",
        "restorePageComment",
    ),
    ("GET", "/diaries", "getDiaries"),
    ("POST", "/diaries", "createDiary"),
    ("GET", "/diaries/{diaryId}/days", "getDiaryDays"),
    ("GET", "/diaries/{diaryId}/runs", "getDiaryRuns"),
    (
        "GET",
        "/diaries/{diaryId}/days/{monthDay}",
        "getDiaryEntriesOn",
    ),
    ("POST", "/diaries/{diaryId}/entries", "createDiaryEntry"),
    (
        "GET",
        "/diaries/{diaryId}/entries/{entryId}",
        "getDiaryEntry",
    ),
    (
        "PATCH",
        "/diaries/{diaryId}/entries/{entryId}",
        "patchDiaryEntry",
    ),
    (
        "DELETE",
        "/diaries/{diaryId}/entries/{entryId}",
        "deleteDiaryEntry",
    ),
    (
        "GET",
        "/diaries/{diaryId}/trash/entries",
        "getDeletedDiaryEntries",
    ),
    (
        "POST",
        "/diaries/{diaryId}/entries/{entryId}/restore",
        "restoreDiaryEntry",
    ),
    (
        "GET",
        "/diaries/{diaryId}/entries/{entryId}/body-versions",
        "getDiaryEntryBodyVersions",
    ),
    (
        "POST",
        "/diaries/{diaryId}/entries/{entryId}/body-versions",
        "keepDiaryEntryBodyVersion",
    ),
    (
        "GET",
        "/diaries/{diaryId}/entries/{entryId}/body-versions/{version}",
        "getDiaryEntryBodyVersion",
    ),
    (
        "POST",
        "/diaries/{diaryId}/entries/{entryId}/body-versions/{version}/restore",
        "restoreDiaryEntryBodyVersion",
    ),
    ("GET", "/courses", "getCourses"),
    ("POST", "/courses", "createCourse"),
    ("GET", "/courses/{courseId}/units", "getUnitTree"),
    ("POST", "/courses/{courseId}/units", "createUnit"),
    ("GET", "/courses/{courseId}/units/{unitId}", "getUnit"),
    ("PATCH", "/courses/{courseId}/units/{unitId}", "patchUnit"),
    ("DELETE", "/courses/{courseId}/units/{unitId}", "deleteUnit"),
    (
        "GET",
        "/courses/{courseId}/units/{unitId}/comments",
        "getUnitComments",
    ),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/comments",
        "createUnitComment",
    ),
    (
        "PATCH",
        "/courses/{courseId}/units/{unitId}/comments/{commentId}",
        "patchUnitComment",
    ),
    (
        "DELETE",
        "/courses/{courseId}/units/{unitId}/comments/{commentId}",
        "deleteUnitComment",
    ),
    (
        "GET",
        "/courses/{courseId}/units/{unitId}/comments/{commentId}/versions",
        "getUnitCommentVersions",
    ),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/comments/{commentId}/restore",
        "restoreUnitComment",
    ),
    (
        "GET",
        "/courses/{courseId}/units/{unitId}/body-versions",
        "getUnitBodyVersions",
    ),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/body-versions",
        "keepUnitBodyVersion",
    ),
    (
        "GET",
        "/courses/{courseId}/units/{unitId}/body-versions/{version}",
        "getUnitBodyVersion",
    ),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/body-versions/{version}/restore",
        "restoreUnitBodyVersion",
    ),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/move",
        "moveUnit",
    ),
    ("GET", "/courses/{courseId}/trash/units", "getDeletedUnits"),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/restore",
        "restoreUnit",
    ),
    ("GET", "/courses/{courseId}/progress", "getMyCourseProgress"),
    (
        "PUT",
        "/courses/{courseId}/units/{unitId}/progress",
        "putUnitProgress",
    ),
    (
        "GET",
        "/courses/{courseId}/progress/summary",
        "getCourseProgressSummary",
    ),
    ("GET", "/courses/{courseId}/meetings", "listCourseMeetings"),
    (
        "POST",
        "/courses/{courseId}/meetings",
        "createCourseMeeting",
    ),
    (
        "PATCH",
        "/courses/{courseId}/meetings/{meetingId}",
        "patchCourseMeeting",
    ),
    (
        "DELETE",
        "/courses/{courseId}/meetings/{meetingId}",
        "deleteCourseMeeting",
    ),
    (
        "PUT",
        "/courses/{courseId}/meetings/{meetingId}/attendance/{userId}",
        "putMeetingAttendance",
    ),
    ("GET", "/courses/{courseId}/exams", "listCourseExams"),
    ("POST", "/courses/{courseId}/exams", "createCourseExam"),
    (
        "PATCH",
        "/courses/{courseId}/exams/{examId}",
        "patchCourseExam",
    ),
    (
        "DELETE",
        "/courses/{courseId}/exams/{examId}",
        "deleteCourseExam",
    ),
    (
        "PUT",
        "/courses/{courseId}/exams/{examId}/my-score",
        "putMyExamScore",
    ),
    (
        "DELETE",
        "/courses/{courseId}/exams/{examId}/my-score",
        "deleteMyExamScore",
    ),
    (
        "POST",
        "/courses/{courseId}/exams/{examId}/results-publication",
        "publishCourseExamResults",
    ),
    (
        "DELETE",
        "/courses/{courseId}/exams/{examId}/results-publication",
        "unpublishCourseExamResults",
    ),
    ("GET", "/courses/{courseId}/reviews", "listMyCourseReviews"),
    (
        "POST",
        "/courses/{courseId}/units/{unitId}/reviews",
        "scheduleUnitReview",
    ),
    (
        "POST",
        "/courses/{courseId}/reviews/{reviewId}/complete",
        "completeUnitReview",
    ),
    (
        "DELETE",
        "/courses/{courseId}/reviews/{reviewId}",
        "deleteUnitReview",
    ),
    ("GET", UNIT_NOTES, "listMyUnitNotes"),
    ("POST", UNIT_NOTES, "createUnitNote"),
    ("PATCH", COURSE_NOTE, "patchUnitNote"),
    ("DELETE", COURSE_NOTE, "deleteUnitNote"),
    ("GET", "/learning/reviews/today", "getWorkspaceTodayReviews"),
    ("GET", "/learning/fsrs/cards", "listFsrsCards"),
    ("POST", "/learning/fsrs/cards", "createFsrsCard"),
    ("PATCH", FSRS_CARD, "patchFsrsCard"),
    ("DELETE", FSRS_CARD, "deleteFsrsCard"),
    (
        "POST",
        "/learning/fsrs/cards/{fsrsCardId}/review",
        "reviewFsrsCard",
    ),
    (
        "GET",
        "/learning/fsrs/cards/{fsrsCardId}/source",
        "resolveFsrsCardSource",
    ),
    ("POST", "/learning/fsrs/import/tsv", "importAnkiTsv"),
    ("GET", "/learning/fsrs/export/tsv", "exportAnkiTsv"),
    ("GET", "/catalogs", "listCatalogs"),
    ("POST", "/catalogs", "createCatalog"),
    ("GET", "/catalogs/{catalogId}", "getCatalog"),
    ("PATCH", "/catalogs/{catalogId}", "updateCatalog"),
    ("DELETE", "/catalogs/{catalogId}", "deleteCatalog"),
    ("GET", "/catalogs/{catalogId}/recap", "getCatalogRecap"),
    ("GET", "/catalog-recap", "getWorkspaceCatalogRecap"),
    ("POST", "/catalog-location/parse", "parseCatalogLocation"),
    ("GET", "/catalog-entries", "listWorkspaceCatalogEntries"),
    ("GET", CATALOG_ENTRIES, "listCatalogEntries"),
    ("POST", CATALOG_ENTRIES, "createCatalogEntry"),
    ("GET", CATALOG_ENTRY, "getCatalogEntry"),
    ("PATCH", CATALOG_ENTRY, "updateCatalogEntry"),
    ("DELETE", CATALOG_ENTRY, "deleteCatalogEntry"),
    ("PUT", CATALOG_COVER, "putCatalogEntryCover"),
    ("GET", CATALOG_COVER, "getCatalogEntryCover"),
    ("DELETE", CATALOG_COVER, "deleteCatalogEntryCover"),
    ("POST", "/reader/clips", "clipReaderUrl"),
    ("GET", "/reader/feeds", "listReaderFeeds"),
    ("POST", "/reader/feeds", "createReaderFeed"),
    ("PATCH", "/reader/feeds/{readerFeedId}", "patchReaderFeed"),
    ("DELETE", "/reader/feeds/{readerFeedId}", "deleteReaderFeed"),
    (
        "POST",
        "/reader/feeds/{readerFeedId}/refresh",
        "refreshReaderFeed",
    ),
    ("POST", "/reader/refresh", "refreshReaderFeeds"),
    ("GET", "/reader/items", "listReaderItems"),
    ("GET", "/reader/items/{readerItemId}", "getReaderItem"),
    ("PATCH", "/reader/items/{readerItemId}", "patchReaderItem"),
    ("DELETE", "/reader/items/{readerItemId}", "deleteReaderItem"),
    (
        "POST",
        "/reader/items/{readerItemId}/highlights",
        "createReaderHighlight",
    ),
    (
        "PATCH",
        "/reader/items/{readerItemId}/highlights/{highlightId}",
        "patchReaderHighlight",
    ),
    (
        "DELETE",
        "/reader/items/{readerItemId}/highlights/{highlightId}",
        "deleteReaderHighlight",
    ),
    (
        "POST",
        "/reader/items/{readerItemId}/highlights/{highlightId}/fsrs-card",
        "createReaderHighlightCard",
    ),
    ("GET", "/courses/{courseId}/schedule", "getCourseSchedule"),
    ("PUT", "/courses/{courseId}/schedule", "putCourseSchedule"),
    (
        "DELETE",
        "/courses/{courseId}/schedule",
        "deleteCourseSchedule",
    ),
    (
        "POST",
        "/courses/{courseId}/schedule/redistribute",
        "redistributeCourseSchedule",
    ),
    (
        "POST",
        "/courses/{courseId}/my-schedule/redistribute",
        "redistributeMyCourseSchedule",
    ),
    (
        "PUT",
        "/courses/{courseId}/units/{unitId}/schedule",
        "putUnitSchedule",
    ),
    ("GET", "/learning/today", "getWorkspaceLearningToday"),
    ("GET", "/today", "getWorkspaceToday"),
    (
        "GET",
        "/containers/{containerId}/my-permissions",
        "getMyContainerPermissions",
    ),
    (
        "POST",
        "/containers/{containerId}/copy-to-workspace",
        "copyContainerToWorkspace",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/{cardId}/duplicate",
        "duplicateCard",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/batch-delete",
        "batchDeleteCards",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/batch-restore",
        "batchRestoreCards",
    ),
    ("POST", "/boards/{boardId}/views", "createBoardView"),
    (
        "POST",
        "/boards/{boardId}/views/{viewId}/move",
        "moveBoardView",
    ),
    (
        "POST",
        "/boards/{boardId}/views/{viewId}/duplicate",
        "duplicateBoardView",
    ),
    (
        "POST",
        "/boards/{boardId}/views/{viewId}/card-moves",
        "moveViewCards",
    ),
    (
        "GET",
        "/boards/{boardId}/cards/{cardId}/comments",
        "getCardComments",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/{cardId}/comments",
        "createCardComment",
    ),
    (
        "PATCH",
        "/boards/{boardId}/cards/{cardId}/comments/{commentId}",
        "patchCardComment",
    ),
    (
        "DELETE",
        "/boards/{boardId}/cards/{cardId}/comments/{commentId}",
        "deleteCardComment",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/{cardId}/comments/{commentId}/restore",
        "restoreCardComment",
    ),
    (
        "GET",
        "/boards/{boardId}/cards/{cardId}/comments/{commentId}/versions",
        "getCardCommentVersions",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/{cardId}/attachments",
        "createCardAttachment",
    ),
    (
        "GET",
        "/boards/{boardId}/cards/{cardId}/attachments",
        "getCardAttachments",
    ),
    (
        "DELETE",
        "/boards/{boardId}/cards/{cardId}/attachments/{attachmentId}",
        "deleteCardAttachment",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/{cardId}/attachments/{attachmentId}/restore",
        "restoreCardAttachment",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/batch-patch",
        "batchPatchCards",
    ),
    (
        "POST",
        "/boards/{boardId}/cards/batch-revert",
        "revertCards",
    ),
    (
        "GET",
        "/boards/{boardId}/card-previews",
        "getBoardCardPreviews",
    ),
    ("GET", "/boards/{boardId}/views", "getBoardViews"),
    ("GET", "/boards/{boardId}/snapshot", "getBoardSnapshot"),
    ("GET", "/boards/{boardId}/forms", "listBoardForms"),
    ("POST", "/boards/{boardId}/forms", "createBoardForm"),
    (
        "PATCH",
        "/boards/{boardId}/forms/{formId}",
        "updateBoardForm",
    ),
    (
        "DELETE",
        "/boards/{boardId}/forms/{formId}",
        "deleteBoardForm",
    ),
    (
        "POST",
        "/boards/{boardId}/forms/{formId}/rotate-token",
        "rotateBoardFormToken",
    ),
    (
        "GET",
        "/boards/{boardId}/cards/{cardId}/form-consent",
        "getCardFormConsent",
    ),
    (
        "GET",
        "/boards/{boardId}/automations",
        "listBoardAutomations",
    ),
    (
        "POST",
        "/boards/{boardId}/automations",
        "createBoardAutomation",
    ),
    (
        "POST",
        "/boards/{boardId}/automations/dry-run",
        "dryRunBoardAutomations",
    ),
    (
        "PATCH",
        "/boards/{boardId}/automations/{automationId}",
        "updateBoardAutomation",
    ),
    (
        "DELETE",
        "/boards/{boardId}/automations/{automationId}",
        "deleteBoardAutomation",
    ),
    (
        "POST",
        "/boards/{boardId}/automations/{automationId}/enable",
        "enableBoardAutomation",
    ),
    (
        "POST",
        "/boards/{boardId}/automations/{automationId}/disable",
        "disableBoardAutomation",
    ),
    (
        "GET",
        "/boards/{boardId}/automations/{automationId}/runs",
        "listBoardAutomationRuns",
    ),
    ("GET", "/boards/{boardId}/views/{viewId}", "getBoardView"),
    (
        "PATCH",
        "/boards/{boardId}/views/{viewId}",
        "patchBoardView",
    ),
    (
        "DELETE",
        "/boards/{boardId}/views/{viewId}",
        "deleteBoardView",
    ),
    (
        "POST",
        "/boards/{boardId}/views/{viewId}/restore",
        "restoreBoardView",
    ),
    ("PATCH", "/categories/{categoryId}", "patchCategory"),
    (
        "PUT",
        "/categories/{categoryId}/containers/{containerId}",
        "putCategoryContainer",
    ),
];
