//! Metadata, input schemas, and cached `tools/list` responses for MCP [`Tool`]s.

use std::sync::LazyLock;

use fvoci_model::ApiTokenScope;
use serde_json::{Value, json};
use utoipa::PartialSchema;

use super::{McpPayload, TOOLS, Tool};
use crate::api::mcp::arguments::{
    DeleteTimeEntryArguments, FindPeopleArguments, GetFileTextArguments, GetItemArguments,
    GetOutlineArguments, ListActivityArguments, ListCardsArguments, ListCommentsArguments,
    ListFilesArguments, ListTimeEntriesArguments, ListUnitReviewsArguments, NoArguments,
    PostCommentArguments, RecordUnitReviewArguments, SaveCardArguments, SaveCardsArguments,
    SavePageOrUnitArguments, SaveTimeEntryArguments, SearchArguments, WorkspaceArguments,
};
use crate::api::mcp::automations::{ListAutomationsArguments, SetAutomationEnabledArguments};
use crate::api::mcp::boards::{
    GetBoardInsightsArguments, ListBoardViewsArguments, ListMyWorkArguments,
};
use crate::api::mcp::bookings::{
    ListBoardFormsArguments, ListBookingsArguments, SetBookingStatusArguments,
};
use crate::api::mcp::calendar::ListCalendarEventsArguments;
use crate::api::mcp::catalog::{ListCatalogEntriesArguments, SaveCatalogEntryArguments};
use crate::api::mcp::fsrs::{
    CreateReviewCardArguments, GetStudyUnitLinksArguments, ListDueReviewCardsArguments,
};
use crate::api::mcp::goals::{ListGoalsArguments, RecordGoalCheckinArguments};
use crate::api::mcp::journals::{
    CreateJournalEntryArguments, GetJournalEntryArguments, ListJournalEntriesArguments,
    ListJournalsArguments, UpdateJournalEntryArguments,
};
use crate::api::mcp::knowledge::{
    GetWorkspaceGraphArguments, ListPageBacklinksArguments, ListPageRevisionsArguments,
    ListUnlinkedMentionsArguments,
};
use crate::api::mcp::papers::{
    PaperExportBibliographyArguments, PaperIngestIdentifierArguments, PaperReadPagesArguments,
    PaperResolveCitationsArguments, PaperSearchArguments, PaperSimilarArguments,
};
use crate::api::mcp::reader::{ClipReaderUrlArguments, ListReaderItemsArguments};
use crate::api::mcp::routines::{ListRoutinesArguments, LogRoutineArguments};
use crate::api::mcp::study::{
    GetFsrsStatsArguments, ReviewFsrsCardArguments, UpdateReviewCardArguments,
};
use crate::api::mcp::time_summary::GetTimeSummaryArguments;
use crate::api::mcp::trips::{
    GetTripArguments, ListTripsArguments, SaveTripExpenseArguments, SaveTripNoteArguments,
};

impl Tool {
    /// What a person reads it as.
    fn title(self) -> &'static str {
        match self {
            Self::ListWorkspaces => "List workspaces",
            Self::GetWorkspaceOverview => "Workspace overview",
            Self::FindPeople => "Find people",
            Self::SearchWorkspace => "Search a workspace",
            Self::ListCards => "List cards",
            Self::GetItem => "Read a card, page or unit",
            Self::GetOutline => "Outline of a wiki or course",
            Self::ListComments => "List comments",
            Self::ListActivity => "Activity of a card",
            Self::ListFiles => "List files",
            Self::GetFileText => "Read extracted file text",
            Self::GetToday => "Today",
            Self::ListTimeEntries => "List time entries",
            Self::ListUnitReviews => "List unit reviews",
            Self::ListDueReviewCards => "List due FSRS review cards",
            Self::GetStudyUnitLinks => "Read study unit links",
            Self::ListAutomations => "List automations of a board",
            Self::PaperSearch => "Search papers and PDF pages",
            Self::PaperReadPages => "Read pages of a paper",
            Self::PaperSimilar => "Papers like one",
            Self::PaperResolveCitations => "Resolve citation keys",
            Self::PaperExportBibliography => "Export papers as BibTeX or RIS",
            Self::ListJournals => "List journals",
            Self::ListJournalEntries => "List journal entries",
            Self::GetJournalEntry => "Read a journal entry",
            Self::SaveCard => "Save a card",
            Self::SaveCards => "Change cards alike",
            Self::SavePageOrUnit => "Save a page or unit",
            Self::PostComment => "Post a comment",
            Self::SaveTimeEntry => "Save a time entry",
            Self::DeleteTimeEntry => "Delete a time entry",
            Self::RecordUnitReview => "Record a unit review",
            Self::CreateReviewCard => "Create a source-anchored FSRS review card",
            Self::SetAutomationEnabled => "Turn an automation on or off",
            Self::PaperIngestIdentifier => "Ingest a paper by DOI or arXiv",
            Self::CreateJournalEntry => "Create a journal entry",
            Self::UpdateJournalEntry => "Update a journal entry",
            Self::ListTrips => "List trips",
            Self::GetTrip => "Read a trip",
            Self::ListRoutines => "List routines",
            Self::ListGoals => "List goals",
            Self::ListReaderItems => "List reader items",
            Self::ListCatalogEntries => "List catalog entries",
            Self::SaveTripNote => "Save a note of a trip",
            Self::SaveTripExpense => "Save an expense of a trip",
            Self::LogRoutine => "Log a routine",
            Self::RecordGoalCheckin => "Check in on a goal",
            Self::ClipReaderUrl => "Clip a page into the reader",
            Self::SaveCatalogEntry => "Save a catalog entry",
            Self::GetBoardInsights => "Numbers of a board",
            Self::ListMyWork => "My work",
            Self::ListBoardViews => "Views of a board",
            Self::ListBoardForms => "Intake forms of a board",
            Self::ListPageBacklinks => "What links to an item",
            Self::ListUnlinkedMentions => "Unlinked mentions of an item",
            Self::GetWorkspaceGraph => "Knowledge graph of a workspace",
            Self::ListPageRevisions => "Revisions of a page",
            Self::GetTimeSummary => "Summary of my time",
            Self::GetActiveTimer => "My running timer",
            Self::GetFsrsStats => "Numbers of my review cards",
            Self::ListCalendarEvents => "Calendar of a workspace",
            Self::ListBookingLinks => "My booking links",
            Self::ListBookings => "Bookings of my links",
            Self::ReviewFsrsCard => "Rate a review card",
            Self::UpdateReviewCard => "Change a review card",
            Self::SetBookingStatus => "Cancel a booking",
        }
    }

    /// What it does, as the agent is told.
    fn description(self) -> &'static str {
        match self {
            Self::ListWorkspaces => {
                "The workspaces this token reaches: those it was given that its owner still works in, \
                 and the owner's own space if it was given that. Start here; every other tool takes a \
                 workspaceId of this list."
            }
            Self::GetWorkspaceOverview => {
                "The workspace in one answer: its name, who the caller is, and every board, wiki and \
                 course they read, with whether they joined it, their role, and for a board the \
                 properties its cards take (cardProperties: ids, types, options). Read it before \
                 list_cards or save_card."
            }
            Self::FindPeople => {
                "Up to ten people of the workspace whose handle or name holds q, as the caller \
                 sees them (no email): the ids to give a card's people property or mention in \
                 Markdown as @[name](fvoci-user://<id>)."
            }
            Self::SearchWorkspace => {
                "Search what the cards, pages and units of the workspace say, by words that a hit's \
                 title and body, or one file it shows, hold together, Korean read by its \
                 morphemes (#12 finds card number 12). Each hit names its container and kind, \
                 with a snippet."
            }
            Self::ListCards => {
                "One page of a board's cards in short (id, number, title, parent, property values, \
                 updatedAt), chosen by title text, parent, assignee, one property's value or a time \
                 of change, and the values the server computes for them (computed: by card id, by \
                 property id, each formula and rollup that comes to something). Property ids and \
                 option ids are in get_workspace_overview."
            }
            Self::GetItem => {
                "A card, a page or a unit with its body in Markdown (bodyMarkdown), whether the body \
                 has blocks Markdown does not hold (hasComplexBlocks: then add to it with \
                 appendMarkdown rather than writing it whole), the items below it and the files it \
                 shows: of a card, the first 50 cards below it (hasMoreChildren: list_cards with \
                 parentId reads them all). A card by id, or by containerId and number; a page or \
                 unit by containerId and id."
            }
            Self::GetOutline => {
                "The tree of a wiki's pages, or of a course's chapters and units with the caller's own \
                 progress (empty for an open course they have not joined), each with updatedAt, \
                 without bodies."
            }
            Self::ListComments => {
                "The comments on a card, page or unit, oldest first, each in Markdown with who wrote \
                 it and when; one an agent wrote names its token (agentTokenName)."
            }
            Self::ListActivity => {
                "What was done to a card, the newest first, a page at a time: its making, each \
                 change of its title, of a property's value (as the card stores it: option and \
                 person ids, dates), of its parent and of whether it is a template, and its coming \
                 back from the trash, each with who did it (actorId) and, for an agent, its token \
                 (actorTokenName). One person's changes of one thing within five minutes are one \
                 line. Its body's changes are not in it."
            }
            Self::ListFiles => {
                "The files uploaded to a board or wiki, or those one card shows: their ids, names \
                 (referenced in Markdown as ![alt](attachments/<name>) for images and \
                 [<name>](attachments/<name>) for files, wrapped in <...> when <name> contains \
                 spaces or parentheses), types and sizes."
            }
            Self::GetFileText => {
                "Read the original filename and extracted searchable text (up to 32 KiB, cut at a \
                 UTF-8 character boundary) of an attachment in a readable board, wiki or course, \
                 by containerId and fileId from list_files or get_item."
            }
            Self::GetToday => {
                "The caller's day in the workspace: their cards due or overdue, units scheduled, \
                 reviews due and meetings coming."
            }
            Self::ListTimeEntries => {
                "One page of the caller's own work and study time entries in the workspace, newest \
                 first, with aggregate duration totals (summary), optionally filtered by time \
                 window (from, to), activity kind, containerId or blockId."
            }
            Self::ListUnitReviews => {
                "The caller's own spaced-repetition reviews for a course (optionally filtered by \
                 unitId and status: all, pending or completed; empty for an unjoined open course), \
                 or, when courseId is left out, pending reviews due today or overdue across every \
                 enrolled course of the workspace."
            }
            Self::ListDueReviewCards => {
                "The caller's own personal FSRS flashcards in the workspace (due cards by default, \
                 or all matching cards when dueOnly is false), ordered by dueAt ascending, with \
                 backend-computed next-interval previews for Again, Hard, Good, and Easy."
            }
            Self::GetStudyUnitLinks => {
                "Read links connected to a study unit in a readable course: caller-readable \
                 backlinks from boards, wikis, and courses, file attachments on the unit, and the \
                 caller's own personal FSRS review cards anchored to the unit or its files."
            }
            Self::ListAutomations => {
                "The automations of a board, for its admins: each rule's name, whether it is on \
                 (enabled) or paused and why, what fires it (trigger), what must hold of the card \
                 (conditions) and what it does (actions), in the order the rules run."
            }
            other => other.extra_description(),
        }
    }

    /// Descriptions for paper RAG, journal and write tools.
    fn extra_description(self) -> &'static str {
        match self {
            Self::PaperSearch => {
                "Search the caller's own private library items and papers explicitly shared with \
                 the workspace by page-level Korean/multilingual text and bibliographic metadata, \
                 and, where the organization's embeddings are on, by the pages nearest the query \
                 in meaning, returning page numbers and original NFC snippets with \
                 character-offset highlights; `vectors` says whether the search ranked by meaning \
                 too, or why it went by the words alone."
            }
            Self::PaperSimilar => {
                "Up to five papers of the library the caller reads in the workspace that are \
                 likest one paper (itemKey or davNodeId), each at its likest page, by the vectors \
                 already made of their pages: nothing is sent to a provider. `vectors` says \
                 whether they were asked (`on`) or why not (`vectors_off`, `indexing`, `busy`, \
                 `timeout`)."
            }
            Self::PaperReadPages => {
                "Read up to 10 pages (capped at 32 KiB total UTF-8) of original NFC text from a \
                 visible paper or WebDAV PDF by itemKey or davNodeId, including permission-filtered \
                 Lab Citation Backlinks from readable board cards and wiki pages."
            }
            Self::PaperResolveCitations => {
                "What citation keys (as [@key] is written in a wiki page or a card) name for the \
                 caller in the workspace: the library item's title, authors, year, venue and DOI, \
                 or null where the caller sees no item of that key. A paper shared with the \
                 workspace comes before the caller's own private one, which is then given as \
                 shadowedOwn; keys ignore case."
            }
            Self::PaperExportBibliography => {
                "The caller's library items as BibTeX or RIS text: those the given citation keys \
                 name, or every item of a scope (all, mine or shared; at most 1,000). Values are \
                 NFC with LaTeX's special characters escaped in BibTeX. The text holds at most \
                 64 KiB, cut after its last whole entry: count is how many entries it holds, \
                 total how many there are, truncated whether some were left out. shadowed lists \
                 each key given that names a paper shared in the workspace while the caller's \
                 own private paper has it too, with the title of theirs (yours)."
            }
            Self::ListJournals => {
                "List the journals (`kind: \"journal\"`) the caller can read in the workspace. \
                 Never returns personal diaries (`kind: \"diary\"`)."
            }
            Self::ListJournalEntries => {
                "List reverse-chronological timeline entries of a readable journal, ordered by \
                 (recordedAt DESC, id DESC) with keyset pagination (beforeRecordedAt/beforeId, \
                 default 50, max 100) and optional from/to timestamp and tag filters."
            }
            Self::GetJournalEntry => {
                "Read one journal entry with its body rendered in Markdown (bodyMarkdown), tags, \
                 recordedAt timestamp, and hasComplexBlocks indicator."
            }
            other => other.write_description(),
        }
    }

    /// What a write tool does, as the agent is told.
    fn write_description(self) -> &'static str {
        match self {
            Self::SaveCard => {
                "Make a card on boardId, or change cardId: title, icon, parent, property values, and \
                 the body, whole (bodyMarkdown, with readAt; refused while people type in it) or \
                 added to (appendMarkdown, which keeps what they type), and how it repeats \
                 (recurrence: completed, it makes its next card). Kept as a version by this token, \
                 and told to the card's people as the agent's."
            }
            Self::SaveCards => {
                "Set or clear the same property values of 1 to 200 cards of one board at once, all \
                 or none: each card changes as save_card with only properties and \
                 deletedProperties would change it. Answers the cards in short."
            }
            Self::SavePageOrUnit => {
                "Make a page of a wiki or a unit (or chapter) of a course, or change one: title, \
                 icon, place, and the body, whole (bodyMarkdown, with readAt; refused while people \
                 type in it) or added to (appendMarkdown). With progress, records the caller's own \
                 progress on a unit: only in a course they joined (403 otherwise)."
            }
            Self::PostComment => {
                "Comment on a card, page or unit, in Markdown, as the caller by this token: the \
                 comment names the token, and whoever follows the item is told."
            }
            Self::SaveTimeEntry => {
                "Log a completed personal time entry in the workspace (optionally linked to a \
                 readable board, course, non-template card or unit), or edit an existing entry of \
                 the caller in this workspace by entryId (kind, startedAt, endedAt, note)."
            }
            Self::DeleteTimeEntry => {
                "Permanently delete one of the caller's own time entries in the workspace by \
                 entryId."
            }
            Self::RecordUnitReview => {
                "Record a personal spaced-repetition review in an enrolled course: complete an \
                 existing review by reviewId (optionally scheduling the follow-up with \
                 scheduleNextIntervalDays and returning suggestedNextIntervalDays), or schedule a \
                 new review on a live unit by unitId with intervalDays and/or scheduledDate."
            }
            Self::CreateReviewCard => {
                "Create a personal Q/A or {{cloze}} FSRS flashcard in the workspace, optionally \
                 anchored to a readable wiki page, board card, study unit, file attachment (with \
                 sourcePageNumber), or forward-compatible academic paper anchor. Requires \
                 can_use_fsrs when entitlements are enabled; never anchors diaries."
            }
            Self::SetAutomationEnabled => {
                "Turn a rule of a board on or off, for its admins: turned on, it is checked against \
                 the board as it is now and runs with the caller's rights from then on; turned \
                 off, it keeps its owner."
            }
            Self::PaperIngestIdentifier => {
                "Ingest an academic paper by DOI or arXiv identifier/URL from allowlisted Crossref \
                 and arXiv endpoints (fetching bibliographic metadata and Open-Access PDF when \
                 available into the caller's private library by default). Requires \
                 can_ingest_doi_arxiv when entitlements are enabled."
            }
            Self::CreateJournalEntry => {
                "Create a new timestamped journal entry in a writable journal with optional title, \
                 recordedAt timestamp (defaults to now), up to 10 normalized tags, and initial \
                 Markdown body. Never reaches personal diaries."
            }
            Self::UpdateJournalEntry => {
                "Update an existing journal entry's title, recordedAt, tags, or body in Markdown \
                 (whole bodyMarkdown with readAt, or conflict-free appendMarkdown)."
            }
            other => other.record_description(),
        }
    }

    /// The schema of what it takes, made from the type its arguments are read into.
    pub(in crate::api::mcp) fn input_schema(self) -> McpPayload {
        let schema = match self {
            Self::ListWorkspaces => NoArguments::schema(),
            Self::GetWorkspaceOverview
            | Self::GetToday
            | Self::GetActiveTimer
            | Self::ListBookingLinks => WorkspaceArguments::schema(),
            Self::FindPeople => FindPeopleArguments::schema(),
            Self::SearchWorkspace => SearchArguments::schema(),
            Self::ListCards => ListCardsArguments::schema(),
            Self::GetItem => GetItemArguments::schema(),
            Self::GetOutline => GetOutlineArguments::schema(),
            Self::ListComments => ListCommentsArguments::schema(),
            Self::ListActivity => ListActivityArguments::schema(),
            Self::ListFiles => ListFilesArguments::schema(),
            Self::GetFileText => GetFileTextArguments::schema(),
            Self::ListTimeEntries => ListTimeEntriesArguments::schema(),
            Self::ListUnitReviews => ListUnitReviewsArguments::schema(),
            Self::ListDueReviewCards => ListDueReviewCardsArguments::schema(),
            Self::GetStudyUnitLinks => GetStudyUnitLinksArguments::schema(),
            Self::ListAutomations => ListAutomationsArguments::schema(),
            Self::PaperSearch => PaperSearchArguments::schema(),
            Self::PaperReadPages => PaperReadPagesArguments::schema(),
            Self::PaperSimilar => PaperSimilarArguments::schema(),
            Self::PaperResolveCitations => PaperResolveCitationsArguments::schema(),
            Self::PaperExportBibliography => PaperExportBibliographyArguments::schema(),
            Self::ListJournals => ListJournalsArguments::schema(),
            Self::ListJournalEntries => ListJournalEntriesArguments::schema(),
            Self::GetJournalEntry => GetJournalEntryArguments::schema(),
            Self::SaveCard => SaveCardArguments::schema(),
            Self::SaveCards => SaveCardsArguments::schema(),
            Self::SavePageOrUnit => SavePageOrUnitArguments::schema(),
            Self::PostComment => PostCommentArguments::schema(),
            Self::SaveTimeEntry => SaveTimeEntryArguments::schema(),
            Self::DeleteTimeEntry => DeleteTimeEntryArguments::schema(),
            Self::RecordUnitReview => RecordUnitReviewArguments::schema(),
            Self::CreateReviewCard => CreateReviewCardArguments::schema(),
            Self::SetAutomationEnabled => SetAutomationEnabledArguments::schema(),
            Self::PaperIngestIdentifier => PaperIngestIdentifierArguments::schema(),
            Self::CreateJournalEntry => CreateJournalEntryArguments::schema(),
            Self::UpdateJournalEntry => UpdateJournalEntryArguments::schema(),
            Self::ListTrips => ListTripsArguments::schema(),
            Self::GetTrip => GetTripArguments::schema(),
            Self::ListRoutines => ListRoutinesArguments::schema(),
            Self::ListGoals => ListGoalsArguments::schema(),
            Self::ListReaderItems => ListReaderItemsArguments::schema(),
            Self::ListCatalogEntries => ListCatalogEntriesArguments::schema(),
            Self::SaveTripNote => SaveTripNoteArguments::schema(),
            Self::SaveTripExpense => SaveTripExpenseArguments::schema(),
            Self::LogRoutine => LogRoutineArguments::schema(),
            Self::RecordGoalCheckin => RecordGoalCheckinArguments::schema(),
            Self::ClipReaderUrl => ClipReaderUrlArguments::schema(),
            Self::SaveCatalogEntry => SaveCatalogEntryArguments::schema(),
            Self::GetBoardInsights => GetBoardInsightsArguments::schema(),
            Self::ListMyWork => ListMyWorkArguments::schema(),
            Self::ListBoardViews => ListBoardViewsArguments::schema(),
            Self::ListBoardForms => ListBoardFormsArguments::schema(),
            Self::ListPageBacklinks => ListPageBacklinksArguments::schema(),
            Self::ListUnlinkedMentions => ListUnlinkedMentionsArguments::schema(),
            Self::GetWorkspaceGraph => GetWorkspaceGraphArguments::schema(),
            Self::ListPageRevisions => ListPageRevisionsArguments::schema(),
            Self::GetTimeSummary => GetTimeSummaryArguments::schema(),
            Self::GetFsrsStats => GetFsrsStatsArguments::schema(),
            Self::ListCalendarEvents => ListCalendarEventsArguments::schema(),
            Self::ListBookings => ListBookingsArguments::schema(),
            Self::ReviewFsrsCard => ReviewFsrsCardArguments::schema(),
            Self::UpdateReviewCard => UpdateReviewCardArguments::schema(),
            Self::SetBookingStatus => SetBookingStatusArguments::schema(),
        };
        McpPayload(serde_json::to_value(schema).expect("a schema is JSON"))
    }

    /// What a client is told of how it behaves.
    fn annotations(self) -> Value {
        let reads = self.scope() == ApiTokenScope::Read;
        json!({
            "title": self.title(),
            "readOnlyHint": reads,
            "destructiveHint": matches!(
                self,
                Self::SaveCard
                    | Self::SaveCards
                    | Self::SavePageOrUnit
                    | Self::SaveTimeEntry
                    | Self::DeleteTimeEntry
                    | Self::UpdateJournalEntry
                    | Self::SaveTripNote
                    | Self::SaveTripExpense
                    | Self::LogRoutine
                    | Self::RecordGoalCheckin
                    | Self::SaveCatalogEntry
                    | Self::ReviewFsrsCard
                    | Self::UpdateReviewCard
                    | Self::SetBookingStatus
            ),
            "idempotentHint": reads,
            "openWorldHint": self == Self::ClipReaderUrl,
        })
    }

    /// The tool as `tools/list` lists it.
    fn listed(self) -> Value {
        json!({
            "name": self.name(),
            "title": self.title(),
            "description": self.description(),
            "inputSchema": self.input_schema(),
            "annotations": self.annotations(),
        })
    }
}

/// The answers to `tools/list`, made once: for a token that reads, and for one that
/// writes.
static LISTED: LazyLock<[McpPayload; 2]> =
    LazyLock::new(|| [listing(ApiTokenScope::Read), listing(ApiTokenScope::Write)]);

/// The answer to `tools/list` for a token of `scope`: the tools it covers, and no
/// other, so that an agent that may only read is not told of what it may not do.
pub(in crate::api::mcp) fn listed_for(scope: ApiTokenScope) -> McpPayload {
    let [read, write] = &*LISTED;
    match scope {
        ApiTokenScope::Read => read.clone(),
        ApiTokenScope::Write => write.clone(),
    }
}

/// The tools a token of `scope` covers, as `tools/list` lists them.
fn listing(scope: ApiTokenScope) -> McpPayload {
    let tools: Vec<Value> = TOOLS
        .into_iter()
        .filter(|tool| scope.covers(tool.scope()))
        .map(Tool::listed)
        .collect();
    McpPayload(json!({ "tools": tools }))
}
