//! The paths of the routes of a workspace, every parameter filled in: about the items
//! of a workspace, or about nothing.

use super::super::common::UNKNOWN_ID;
use super::{About, Items, THUMBS_UP, fill_with_nothing, workspace_routes};

impl Items<'_> {
    /// The path of `template` under `workspace` about these items, or about nothing:
    /// every parameter filled in.
    pub(super) fn path(&self, template: &str, workspace: &str, about: About) -> String {
        let absent = about == About::Nothing;
        let pick = |there: &str, nothing: &'static str| -> String {
            if absent { nothing } else { there }.to_owned()
        };
        let subscriber = if absent {
            self.subscriber.1
        } else {
            self.subscriber.0
        };
        let comment_id = if template.contains("/courses/") {
            &self.unit_comment.id
        } else {
            &self.comment.id
        };
        let number = self.card.number.expect("the card has a number").to_string();
        let filled = template
            .trim_start_matches("/api/v1")
            .replace("{workspaceId}", workspace)
            .replace("{containerId}", &pick(&self.board.id, UNKNOWN_ID))
            .replace("{boardId}", &pick(&self.board.id, UNKNOWN_ID))
            .replace("{viewId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{formId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{automationId}", &pick(self.automation, UNKNOWN_ID))
            .replace("{cardId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{templateId}", UNKNOWN_ID)
            .replace("{fsrsCardId}", UNKNOWN_ID)
            .replace("{catalogId}", UNKNOWN_ID)
            .replace("{readerFeedId}", UNKNOWN_ID)
            .replace("{readerItemId}", UNKNOWN_ID)
            .replace("{highlightId}", UNKNOWN_ID)
            .replace("{routineId}", UNKNOWN_ID)
            .replace("{logDate}", "2026-07-10")
            .replace("{attachmentId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{blockId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{threadId}", UNKNOWN_ID)
            .replace("{messageId}", UNKNOWN_ID)
            .replace("{targetKind}", "block")
            .replace("{syncedBlockId}", UNKNOWN_ID)
            .replace("{targetId}", &pick(&self.card.id, UNKNOWN_ID))
            .replace("{wikiId}", &pick(&self.page.container_id, UNKNOWN_ID))
            .replace("{pageId}", &pick(&self.page.id, UNKNOWN_ID))
            .replace("{commentId}", &pick(comment_id, UNKNOWN_ID))
            .replace(
                "{diaryId}",
                &pick(
                    self.entry.map_or(UNKNOWN_ID, |entry| &entry.container_id),
                    UNKNOWN_ID,
                ),
            )
            .replace(
                "{entryId}",
                &pick(self.entry.map_or(UNKNOWN_ID, |entry| &entry.id), UNKNOWN_ID),
            )
            .replace("{courseId}", &pick(&self.unit.container_id, UNKNOWN_ID))
            .replace("{unitId}", &pick(&self.unit.id, UNKNOWN_ID))
            .replace("{meetingId}", &pick(&self.unit.id, UNKNOWN_ID))
            .replace("{examId}", &pick(&self.unit.id, UNKNOWN_ID))
            .replace("{reviewId}", UNKNOWN_ID)
            .replace("{noteId}", UNKNOWN_ID)
            .replace("{tripId}", &pick(&self.board.id, UNKNOWN_ID))
            .replace("{journalId}", &pick(&self.board.id, UNKNOWN_ID))
            .replace("{travelerId}", UNKNOWN_ID)
            .replace("{stopId}", UNKNOWN_ID)
            .replace("{dayDate}", "2026-07-10")
            .replace("{itemId}", UNKNOWN_ID)
            .replace("{bookingId}", UNKNOWN_ID)
            .replace("{expenseId}", UNKNOWN_ID)
            .replace("{taskId}", UNKNOWN_ID)
            .replace("{contactId}", UNKNOWN_ID)
            .replace("{monthDay}", "02-29")
            .replace("{fileId}", &pick(self.file, "missing-file"))
            .replace("{uploadId}", &pick(self.upload_id, "missing-upload"))
            .replace(
                "{userId}",
                &if template.contains("/subscriptions/") {
                    subscriber.to_owned()
                } else {
                    pick(self.user, UNKNOWN_ID)
                },
            )
            .replace("{invitationId}", &pick(self.invitation, UNKNOWN_ID))
            .replace("{teamId}", &pick(self.team, UNKNOWN_ID))
            .replace("{partNumber}", "1")
            .replace("{version}", "1")
            .replace("{fromVersion}", "1")
            .replace("{toVersion}", "1")
            // The card's number on its board; of nothing, one that no card has.
            .replace("{number}", &pick(&number, "999999"))
            .replace("{leaseId}", UNKNOWN_ID)
            .replace("{itemKey}", "ABCD2345")
            .replace("{davNodeId}", UNKNOWN_ID)
            .replace("{citationId}", UNKNOWN_ID)
            .replace("{nodeId}", UNKNOWN_ID)
            .replace("{categoryId}", &pick(self.category, UNKNOWN_ID))
            // An emoji is one, of something or of nothing.
            .replace("{emoji}", THUMBS_UP);
        fill_with_nothing(&super::extra::of_nothing(filled))
    }
}

/// The operations of [`workspace_routes`] that refuse a caller without a session, or a
/// session the workspace does not take, with 401: all but the secret accounting data
/// module's, which answer whoever they are hidden from as a path of no route (404, as
/// `organization_boundary_round2/accounting_data.rs` and the API tests check).
pub(in super::super) fn refusing_routes()
-> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    workspace_routes().filter(|(_, suffix, _)| !suffix.starts_with("/accounting-data/"))
}
