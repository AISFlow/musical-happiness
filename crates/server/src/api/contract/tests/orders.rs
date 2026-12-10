//! Every operation that answers a list says in which order, in words of its description.

use serde_json::Value;

use super::super::document;

/// What each operation that answers a list says about the order of the list: words
/// of its description, or of the description of its answer.
const ORDERS: &[(&str, &str)] = &[
    ("batchPatchCards", "in the order of `cardIds`"),
    (
        "duplicateContainer",
        "in the order of the source board's, oldest first",
    ),
    ("getApiTokens", "the newest first"),
    ("getBoardCardPreviews", "Oldest first, all of them at once"),
    ("getBoardViews", "Oldest first"),
    ("getCardActivity", "the newest first"),
    ("getCardAttachments", "Oldest first"),
    ("getCardBodyVersions", "The newest first"),
    ("getCardCommentVersions", "the first one first"),
    ("getCardComments", "oldest first"),
    ("getCards", "Oldest first; the pages cut that order"),
    ("getCategories", "by `sortOrder`, lowest first"),
    (
        "getContainerTeams",
        "Ordered by team name in any letter case, by code point, then by identifier",
    ),
    ("getCourses", "Oldest first"),
    ("getDavTokens", "newest first"),
    (
        "getDeletedCards",
        "The last deleted first; the pages cut that order",
    ),
    (
        "getDeletedContainers",
        "The last deleted first; the pages cut that order",
    ),
    (
        "getDeletedDavNodes",
        "The last deleted first; the pages cut that order",
    ),
    ("getDeletedDiaryEntries", "the last deleted first"),
    ("getDeletedJournalEntries", "Most recently deleted first"),
    (
        "getDeletedPages",
        "The last deleted first; the pages cut that order",
    ),
    (
        "getDeletedUnits",
        "The last deleted first; the pages cut that order",
    ),
    ("getDiaries", "oldest first"),
    ("getDiaryDays", "the earliest first"),
    ("getDiaryEntriesOn", "the latest year first"),
    ("getDiaryEntryBodyVersions", "the newest first"),
    ("getDiaryRuns", "the earliest first"),
    ("getFavorites", "in their order"),
    ("getFileVersions", "The newest first"),
    ("getInvitations", "The newest first"),
    ("getJournalEntryBodyVersions", "newest first"),
    ("getJournals", "Oldest first"),
    ("getMembers", "By the identifier of the user"),
    ("getMyCourseProgress", "ordered by `unitId`"),
    ("getMyIdentities", "Oldest first"),
    ("getMyMemberships", "By the identifier of the board"),
    ("getMyOrgDeletions", "the soonest to go first"),
    ("getMyOrganizations", "Oldest first"),
    ("getMyPasskeys", "oldest first"),
    ("getMyWorkspaces", "the oldest workspace first"),
    ("getNotifications", "the newest first"),
    ("getOrgApiTokens", "the newest first"),
    ("getOrgAudit", "the newest first"),
    ("getOrgMembers", "the oldest member first"),
    ("getOrgWorkspaces", "the oldest first"),
    ("getPageBodyVersions", "the newest first"),
    ("getPageCommentVersions", "the first one first"),
    ("getPageComments", "oldest first"),
    (
        "getPageTree",
        "By `order` as strings compare by code unit, then by `id`",
    ),
    ("getReferencesTo", "Oldest first"),
    (
        "getSharedBlocks",
        "Oldest first; the blocks that one request made come in the order that request had them in",
    ),
    ("getSharedCardPreviews", "Oldest first"),
    ("getSharedCards", "Oldest first; the pages cut that order"),
    (
        "getSharedJournalTags",
        "Ordered by live entry count descending, then alphabetically",
    ),
    (
        "getSharedPageTree",
        "By `order` as strings compare by code unit, then by `id`",
    ),
    (
        "getSharedUnitTree",
        "By `order` as strings compare by code unit, then by `id`",
    ),
    (
        "getSubscriptions",
        "Oldest first, and by the identifier of the block",
    ),
    (
        "getTeams",
        "ordered by name in any letter case, by code point",
    ),
    ("getTemplates", "Each of the two oldest first"),
    ("getTripNoteBodyVersions", "the newest first"),
    ("getTripNoteCommentVersions", "the first one first"),
    ("getTripNoteComments", "oldest first"),
    ("getUnitBodyVersions", "the newest first"),
    ("getUnitCommentVersions", "the first one first"),
    ("getUnitComments", "oldest first"),
    (
        "getUnitTree",
        "By `order` as strings compare by code unit, then by `id`",
    ),
    ("getUnlinkedMentions", "the one changed last first"),
    ("getWikis", "Oldest first"),
    ("getWorkspaceAudit", "the newest first"),
    ("getWorkspaceBoards", "Oldest first"),
    ("getWorkspaceMembers", "The oldest membership first"),
    (
        "getWorkspaceTodayReviews",
        "Ordered by `scheduledDate` ascending",
    ),
    ("getWorkspaceUsers", "Oldest account first"),
    (
        "getWorkspaceUsersById",
        "Oldest account first, not in the order of the request",
    ),
    ("listBlockCitations", "oldest first"),
    ("listBoardAutomationRuns", "the newest first"),
    ("listBoardAutomations", "the oldest first"),
    (
        "listBoardCardTemplates",
        "default template first then oldest first",
    ),
    ("listBoardForms", "the oldest first"),
    ("listBookedSlots", "the latest first"),
    ("listBookingPages", "the oldest first"),
    ("listCardCitations", "oldest first"),
    ("listCardFiles", "oldest first"),
    ("listCatalogs", "by `sortOrder`, then the oldest first"),
    ("listContainerFiles", "oldest first"),
    (
        "listCourseExams",
        "ordered by `examDate` ascending (exams without a date last), then by `createdAt` and `id`",
    ),
    (
        "listCourseMeetings",
        "ordered by `startsAt` ascending, then by `id`",
    ),
    ("listInlineCommentThreads", "oldest first"),
    ("listJournalEntryRevisionSeals", "newest first"),
    (
        "listJournalTags",
        "ordered by live entry count descending, then alphabetically",
    ),
    (
        "listMyCourseReviews",
        "Ordered by `scheduledDate` ascending",
    ),
    ("listMyUnitNotes", "Ordered by `createdAt` descending"),
    ("listOrgVerifiedDomains", "Listed oldest first"),
    ("listPageRevisionSeals", "newest revision first"),
    (
        "listTripExpenses",
        "ordered by `expenseDate` ascending, then `createdAt`, then `id`",
    ),
    (
        "listTripTravelers",
        "ordered by `sortOrder` ascending, then by `id`",
    ),
    (
        "listTrips",
        "ordered by `createdAt` descending, then by `id`",
    ),
    ("listWebhookDeliveries", "the newest first"),
    ("listWebhooks", "The oldest first"),
    ("listWorkspaceContainers", "Oldest first"),
    ("reorderCardProperties", "in their new order"),
    ("reorderCategories", "in their new order"),
    ("reorderCategoryContainers", "in their new order"),
    ("resolveReferences", "in the order they were first named"),
    ("searchPublicSite", "the best first"),
    ("searchReferences", "the one changed last first"),
    ("searchWorkspaceBoards", "Oldest first"),
    ("searchWorkspaceContent", "The best match first"),
];

/// Whether what an operation answers is a list, or boards with their blocks.
fn answers_a_list(responses: &Value) -> bool {
    responses
        .as_object()
        .expect("responses")
        .iter()
        .filter(|(status, _)| status.starts_with('2'))
        .any(|(_, response)| {
            let schema = &response["content"]["application/json"]["schema"];
            schema["type"] == "array"
                || [
                    "#/components/schemas/ContainersAndBlocks",
                    "#/components/schemas/CardsOfPage",
                ]
                .contains(&schema["$ref"].as_str().unwrap_or_default())
        })
}

#[test]
fn every_list_says_its_order() {
    let text = document().expect("the document");
    let document: Value = serde_json::from_str(&text).expect("JSON");
    let mut lists = Vec::new();
    for item in document["paths"].as_object().expect("paths").values() {
        for operation in item.as_object().expect("a path item").values() {
            if !answers_a_list(&operation["responses"]) {
                continue;
            }
            let id = operation["operationId"].as_str().expect("an operation id");
            let said: String = [&operation["description"]]
                .into_iter()
                .chain(
                    operation["responses"]
                        .as_object()
                        .expect("responses")
                        .values()
                        .map(|response| &response["description"]),
                )
                .filter_map(Value::as_str)
                .flat_map(str::split_whitespace)
                .collect::<Vec<_>>()
                .join(" ");
            let order = ORDERS
                .iter()
                .find(|(operation, _)| *operation == id)
                .map(|(_, order)| *order);
            let Some(order) = order else {
                panic!("{id} answers a list and ORDERS does not say in which order");
            };
            assert!(
                said.contains(order),
                "{id} is to say its list comes {order:?}; it says: {said}"
            );
            lists.push(id.to_owned());
        }
    }
    lists.sort_unstable();
    let named: Vec<&str> = ORDERS.iter().map(|(operation, _)| *operation).collect();
    assert_eq!(lists, named, "the operations that answer a list");
}
