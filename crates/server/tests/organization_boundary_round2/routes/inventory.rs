//! Inventory of every operation under `/w/{workspaceId}`.

#[path = "inventory_blocks.rs"]
mod inventory_blocks;
#[path = "inventory_journals.rs"]
mod inventory_journals;
#[path = "inventory_tail.rs"]
mod inventory_tail;

use std::sync::LazyLock;

/// A route: its method, its path suffix and its operation ID.
type Route = (&'static str, &'static str, &'static str);

pub(in super::super) fn workspace_routes() -> impl Iterator<Item = &'static Route> {
    static ROUTES: LazyLock<Vec<Route>> = LazyLock::new(|| {
        let written = |table: &'static str| crate::rows(table).map(route);
        let mut routes: Vec<Route> = written(WORKSPACE_ROUTES_HEAD).collect();
        routes.extend(written(inventory_tail::WORKSPACE_ROUTES_TAIL));
        routes.extend(written(inventory_blocks::BLOCK_ROUTES));
        routes.extend(written(inventory_journals::JOURNAL_ROUTES));
        routes.extend(written(super::reach::LIBRARY_ROUTES));
        routes
    });
    ROUTES.iter()
}

/// The route a row of a table says, in three words: its method, its path suffix, which
/// begins with `/`, and its operation. The workspace itself has no suffix, written `-`,
/// so that a row that lost its path is no route.
fn route(row: &'static str) -> Route {
    let words: Vec<&str> = row.split_whitespace().collect();
    match words[..] {
        [method, "-", operation] => (method, "", operation),
        [method, suffix, operation] if suffix.starts_with('/') => (method, suffix, operation),
        _ => panic!("a route is a method, a path suffix and an operation: {row}"),
    }
}

// Method, path suffix (`-` for none), operation ID, a route to a line: every operation under
// `/w/{workspaceId}`, also compared against the published contract. A parameter of the
// path is filled in with an identifier of nothing; `{partNumber}` with 1, `{emoji}` with 👍.
pub(in super::super) const WORKSPACE_ROUTES_HEAD: &str = "
    GET - getWorkspace
    GET /accounting-data/status getAccountingDataStatus
    GET /accounting-data/dictionary getAccountingDictionary
    POST /accounting-data/preview previewAccountingExtraction
    POST /accounting-data/export-to-drive exportAccountingExtraction
    POST /accounting-data/lineage resolveAccountingLineage
    GET /containers/{containerId}/teams getContainerTeams
    PUT /containers/{containerId}/teams/{teamId} setContainerTeam
    DELETE /containers/{containerId}/teams/{teamId} removeContainerTeam
    GET /teams getTeams
    POST /teams createTeam
    PUT /teams/{teamId} renameTeam
    DELETE /teams/{teamId} deleteTeam
    PUT /teams/{teamId}/members/{userId} addTeamMember
    DELETE /teams/{teamId}/members/{userId} removeTeamMember
    GET /archive/export exportWorkspaceArchive
    POST /archive/import importArchive
    POST /migrations/inspect inspectMigration
    POST /migrations/commit commitMigration
    GET /audit getWorkspaceAudit
    POST /boards createBoard
    POST /boards/preview-spreadsheet previewSpreadsheet
    POST /boards/import-spreadsheet importSpreadsheetBoard
    POST /boards/{boardId}/import-spreadsheet importSpreadsheetCards
    GET /boards getWorkspaceBoards
    GET /containers listWorkspaceContainers
    GET /overview getWorkspaceOverview
    GET /entry getWorkspaceEntry
    GET /ai getAiStatus
    POST /ai/assist aiAssist
    POST /ai/ask aiAskWorkspace
    POST /boards/{boardId}/ai-autofill aiAutofillBoard
    GET /containers/{containerId}/files listContainerFiles
    POST /cards/{cardId}/body/markdown appendCardMarkdown
    GET /boards/{boardId}/cards/{cardId}/files listCardFiles
    GET /boards/search?q=secret searchWorkspaceBoards
    GET /search?q=secret searchWorkspaceContent
    DELETE /containers/{containerId} deleteContainer
    GET /containers/{containerId} getContainer
    PATCH /containers/{containerId} patchContainer
    GET /containers/{containerId}/archive/export exportContainerArchive
    GET /containers/{containerId}/markdown/export exportContainerMarkdown
    POST /boards/{boardId}/cards createCard
    GET /boards/{boardId}/cards getCards
    GET /boards/{boardId}/cards/by-number/{number} getCardByNumber
    POST /containers/{containerId}/duplicate duplicateContainer
    POST /containers/{containerId}/files uploadFile
    GET /containers/{containerId}/files/{fileId} getFile
    GET /containers/{containerId}/files/{fileId}/info getFileRecord
    GET /containers/{containerId}/files/{fileId}/versions getFileVersions
    POST /containers/{containerId}/files/{fileId}/versions addFileVersion
    GET /containers/{containerId}/files/{fileId}/versions/{version} getFileVersion
    GET /containers/{containerId}/files/{fileId}/versions/{fromVersion}/diff/{toVersion} getFileVersionDiff
    POST /containers/{containerId}/files/{fileId}/versions/{version}/restore restoreFileVersion
    GET /containers/{containerId}/files/{fileId}/lease getFileLease
    PUT /containers/{containerId}/files/{fileId}/lease holdFileLease
    DELETE /containers/{containerId}/files/{fileId}/lease/{leaseId} releaseFileLease
    POST /containers/{containerId}/join joinContainer
    POST /containers/{containerId}/leave leaveContainer
    POST /containers/{containerId}/members addMember
    GET /containers/{containerId}/members getMembers
    DELETE /containers/{containerId}/members/{userId} removeMember
    PUT /containers/{containerId}/members/{userId} updateMember
    PUT /boards/{boardId}/property-order reorderCardProperties
    GET /containers/{containerId}/public-link getPublicLink
    POST /containers/{containerId}/public-link setPublicLink
    GET /containers/{containerId}/public-site getPublicSiteSettings
    PUT /containers/{containerId}/public-site setPublicSiteSettings
    DELETE /containers/{containerId}/public-site deletePublicSiteSettings
    GET /boards/{boardId}/trash/cards getDeletedCards
    POST /containers/{containerId}/restore restoreContainer
    GET /cards/{cardId} getCard
    PATCH /cards/{cardId} patchCard
    GET /cards/{cardId}/activity getCardActivity
    GET /cards/{cardId}/body-versions getCardBodyVersions
    POST /cards/{cardId}/body-versions keepCardBodyVersion
    GET /cards/{cardId}/body-versions/{version} getCardBodyVersion
    POST /cards/{cardId}/body-versions/{version}/restore restoreCardBodyVersion
    # A person's stars in the workspace: theirs alone, of what they read there.
    GET /favorites getFavorites
    PUT /favorites/{targetId} putFavorite
    DELETE /favorites/{targetId} deleteFavorite
    PUT /favorite-order reorderFavorites
    POST /categories createCategory
    DELETE /categories/{categoryId} deleteCategory
    PUT /categories/{categoryId}/container-order reorderCategoryContainers
    PUT /category-order reorderCategories
    GET /members getWorkspaceMembers
    PUT /members/{user} setWorkspaceRole
    DELETE /members/{user} removeWorkspaceMember
    POST /onboard onboard
    POST /references/resolve resolveReferences
    GET /references/search?q=secret searchReferences
    GET /references/to/{blockId} getReferencesTo
    GET /graph getWorkspaceGraph
    PUT /guest-invitations setGuestInvitations
    GET /invitations getInvitations
    POST /invitations createInvitation
    POST /invitations/mail emailInvitation
    DELETE /invitations/{invitation} revokeInvitation
    POST /subscriptions createSubscription
    DELETE /subscriptions/{blockId}/{userId} deleteSubscription
    GET /subscriptions/{userId} getSubscriptions
    GET /templates getTemplates
    POST /starter-templates createStarterTemplate
    GET /trash/containers getDeletedContainers
    DELETE /trash emptyWorkspaceTrash
    DELETE /trash/containers/{containerId} purgeDeletedContainer
    GET /trash/files getDeletedDavNodes
    POST /trash/files/{nodeId}/restore restoreDeletedDavNode
    DELETE /trash/files/{nodeId} purgeDeletedDavNode
    OPTIONS /uploads tusOptions
    POST /uploads tusCreate
    DELETE /uploads/{uploadId} tusTerminate
    HEAD /uploads/{uploadId} tusHead
    PATCH /uploads/{uploadId} tusPatch
    POST /signed-uploads openSignedUpload
    POST /signed-uploads/{uploadId}/urls signSignedUpload
    POST /signed-uploads/{uploadId}/commit commitSignedUpload
    DELETE /signed-uploads/{uploadId} cancelSignedUpload
    GET /users getWorkspaceUsers
    POST /users getWorkspaceUsersById
    GET /users/{userId} getWorkspaceUser
    GET /wikis getWikis
    POST /wikis createWiki
    GET /wikis/{wikiId}/pages getPageTree
    POST /wikis/{wikiId}/pages createPage
    POST /wikis/{wikiId}/pages/import importPage
    GET /wikis/{wikiId}/pages/{pageId} getPage
    PATCH /wikis/{wikiId}/pages/{pageId} patchPage
    DELETE /wikis/{wikiId}/pages/{pageId} deletePage
    GET /wikis/{wikiId}/pages/{pageId}/properties getPageProperties
    PUT /wikis/{wikiId}/pages/{pageId}/properties putPageProperties
    POST /wikis/{wikiId}/pages/from-stub createPageFromStub
    GET /wikis/{wikiId}/export-obsidian.zip exportObsidianVault
    POST /notes/query queryNotes
    GET /blocks/{blockId}/unlinked-mentions getUnlinkedMentions
    POST /blocks/{blockId}/unlinked-mentions/link linkUnlinkedMention
    GET /boards/{boardId}/views/{viewId}/export-canvas exportCanvas
    POST /boards/{boardId}/import-canvas importCanvas
    GET /wikis/{wikiId}/pages/{pageId}/comments getPageComments
    POST /wikis/{wikiId}/pages/{pageId}/comments createPageComment
    PATCH /wikis/{wikiId}/pages/{pageId}/comments/{commentId} patchPageComment
    DELETE /wikis/{wikiId}/pages/{pageId}/comments/{commentId} deletePageComment
    GET /wikis/{wikiId}/pages/{pageId}/comments/{commentId}/versions getPageCommentVersions
    GET /wikis/{wikiId}/pages/{pageId}/body-versions getPageBodyVersions
    POST /wikis/{wikiId}/pages/{pageId}/body-versions keepPageBodyVersion
    GET /wikis/{wikiId}/pages/{pageId}/body-versions/{version} getPageBodyVersion
    POST /wikis/{wikiId}/pages/{pageId}/body-versions/{version}/restore restorePageBodyVersion
    GET /wikis/{wikiId}/pages/{pageId}/body-versions/{fromVersion}/diff/{toVersion} getPageBodyVersionDiff
    GET /wikis/{wikiId}/pages/{pageId}/seals listPageRevisionSeals
    POST /wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal sealPageBodyVersion
    GET /wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/verify verifyPageRevisionSeal
    POST /wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/sign-off counterSignPageRevisionSeal
    GET /wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/receipt downloadPageRevisionSealReceipt
    POST /wikis/{wikiId}/pages/{pageId}/move movePage
    POST /wikis/{wikiId}/pages/{pageId}/duplicate duplicatePage
    GET /wikis/{wikiId}/trash/pages getDeletedPages
    POST /wikis/{wikiId}/pages/{pageId}/restore restorePage
    POST /wikis/{wikiId}/pages/{pageId}/comments/{commentId}/restore restorePageComment
    GET /diaries getDiaries
    POST /diaries createDiary
    POST /diaries/import importDiaryDayOne
    GET /diaries/{diaryId}/days getDiaryDays
    GET /diaries/{diaryId}/runs getDiaryRuns
    GET /diaries/{diaryId}/days/{monthDay} getDiaryEntriesOn
    POST /diaries/{diaryId}/entries createDiaryEntry
    GET /diaries/{diaryId}/entries/{entryId} getDiaryEntry
    PATCH /diaries/{diaryId}/entries/{entryId} patchDiaryEntry
    DELETE /diaries/{diaryId}/entries/{entryId} deleteDiaryEntry
    GET /diaries/{diaryId}/trash/entries getDeletedDiaryEntries
    POST /diaries/{diaryId}/entries/{entryId}/restore restoreDiaryEntry
    GET /diaries/{diaryId}/entries/{entryId}/body-versions getDiaryEntryBodyVersions
    POST /diaries/{diaryId}/entries/{entryId}/body-versions keepDiaryEntryBodyVersion
    GET /diaries/{diaryId}/entries/{entryId}/body-versions/{version} getDiaryEntryBodyVersion
    POST /diaries/{diaryId}/entries/{entryId}/body-versions/{version}/restore restoreDiaryEntryBodyVersion
    GET /courses getCourses
    POST /courses createCourse
    GET /courses/{courseId}/units getUnitTree
    POST /courses/{courseId}/units createUnit
    GET /courses/{courseId}/units/{unitId} getUnit
    PATCH /courses/{courseId}/units/{unitId} patchUnit
    DELETE /courses/{courseId}/units/{unitId} deleteUnit
    GET /courses/{courseId}/units/{unitId}/comments getUnitComments
    POST /courses/{courseId}/units/{unitId}/comments createUnitComment
    PATCH /courses/{courseId}/units/{unitId}/comments/{commentId} patchUnitComment
    DELETE /courses/{courseId}/units/{unitId}/comments/{commentId} deleteUnitComment
    GET /courses/{courseId}/units/{unitId}/comments/{commentId}/versions getUnitCommentVersions
    POST /courses/{courseId}/units/{unitId}/comments/{commentId}/restore restoreUnitComment
    GET /courses/{courseId}/units/{unitId}/body-versions getUnitBodyVersions
    POST /courses/{courseId}/units/{unitId}/body-versions keepUnitBodyVersion
    GET /courses/{courseId}/units/{unitId}/body-versions/{version} getUnitBodyVersion
    POST /courses/{courseId}/units/{unitId}/body-versions/{version}/restore restoreUnitBodyVersion
    POST /courses/{courseId}/units/{unitId}/move moveUnit
    GET /courses/{courseId}/trash/units getDeletedUnits
    POST /courses/{courseId}/units/{unitId}/restore restoreUnit
    POST /synced-blocks createSyncedBlock
    GET /synced-blocks/{syncedBlockId} getSyncedBlock
    PUT /synced-blocks/{syncedBlockId} updateSyncedBlock
    DELETE /synced-blocks/{syncedBlockId} deleteSyncedBlock
    GET /boards/{boardId}/card-templates listBoardCardTemplates
    POST /boards/{boardId}/card-templates createBoardCardTemplate
    PATCH /boards/{boardId}/card-templates/{templateId} updateBoardCardTemplate
    DELETE /boards/{boardId}/card-templates/{templateId} deleteBoardCardTemplate
    POST /boards/{boardId}/card-templates/{templateId}/instantiate instantiateBoardCardTemplate
";
