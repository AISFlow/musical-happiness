//! The tools there are: what each is called, the order they are listed in and the scope of
//! the token each needs.

use fvoci_model::ApiTokenScope;

/// A tool of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::api::mcp) enum Tool {
    ListWorkspaces,
    GetWorkspaceOverview,
    FindPeople,
    SearchWorkspace,
    ListCards,
    GetItem,
    GetOutline,
    ListComments,
    ListActivity,
    ListFiles,
    GetFileText,
    GetToday,
    ListTimeEntries,
    ListUnitReviews,
    ListDueReviewCards,
    GetStudyUnitLinks,
    ListAutomations,
    PaperSearch,
    PaperReadPages,
    PaperSimilar,
    ListJournals,
    ListJournalEntries,
    GetJournalEntry,
    SaveCard,
    SaveCards,
    SavePageOrUnit,
    PostComment,
    SaveTimeEntry,
    DeleteTimeEntry,
    RecordUnitReview,
    CreateReviewCard,
    SetAutomationEnabled,
    PaperIngestIdentifier,
    PaperResolveCitations,
    PaperExportBibliography,
    CreateJournalEntry,
    UpdateJournalEntry,
    ListTrips,
    GetTrip,
    ListRoutines,
    ListGoals,
    ListReaderItems,
    ListCatalogEntries,
    SaveTripNote,
    SaveTripExpense,
    LogRoutine,
    RecordGoalCheckin,
    ClipReaderUrl,
    SaveCatalogEntry,
    GetBoardInsights,
    ListMyWork,
    ListBoardViews,
    ListBoardForms,
    ListPageBacklinks,
    ListUnlinkedMentions,
    GetWorkspaceGraph,
    ListPageRevisions,
    GetTimeSummary,
    GetActiveTimer,
    GetFsrsStats,
    ListCalendarEvents,
    ListBookingLinks,
    ListBookings,
    ReviewFsrsCard,
    UpdateReviewCard,
    SetBookingStatus,
}

/// Every tool, in the order they are listed: those that read, then those that write.
pub(in crate::api::mcp) const TOOLS: [Tool; 66] = [
    Tool::ListWorkspaces,
    Tool::GetWorkspaceOverview,
    Tool::FindPeople,
    Tool::SearchWorkspace,
    Tool::ListCards,
    Tool::GetItem,
    Tool::GetOutline,
    Tool::ListComments,
    Tool::ListActivity,
    Tool::ListFiles,
    Tool::GetFileText,
    Tool::GetToday,
    Tool::ListTimeEntries,
    Tool::ListUnitReviews,
    Tool::ListDueReviewCards,
    Tool::GetStudyUnitLinks,
    Tool::ListAutomations,
    Tool::PaperSearch,
    Tool::PaperReadPages,
    Tool::PaperSimilar,
    Tool::PaperResolveCitations,
    Tool::PaperExportBibliography,
    Tool::ListJournals,
    Tool::ListJournalEntries,
    Tool::GetJournalEntry,
    Tool::ListTrips,
    Tool::GetTrip,
    Tool::ListRoutines,
    Tool::ListGoals,
    Tool::ListReaderItems,
    Tool::ListCatalogEntries,
    Tool::GetBoardInsights,
    Tool::ListMyWork,
    Tool::ListBoardViews,
    Tool::ListBoardForms,
    Tool::ListPageBacklinks,
    Tool::ListUnlinkedMentions,
    Tool::GetWorkspaceGraph,
    Tool::ListPageRevisions,
    Tool::GetTimeSummary,
    Tool::GetActiveTimer,
    Tool::GetFsrsStats,
    Tool::ListCalendarEvents,
    Tool::ListBookingLinks,
    Tool::ListBookings,
    Tool::SaveCard,
    Tool::SaveCards,
    Tool::SavePageOrUnit,
    Tool::PostComment,
    Tool::SaveTimeEntry,
    Tool::DeleteTimeEntry,
    Tool::RecordUnitReview,
    Tool::CreateReviewCard,
    Tool::SetAutomationEnabled,
    Tool::PaperIngestIdentifier,
    Tool::CreateJournalEntry,
    Tool::UpdateJournalEntry,
    Tool::SaveTripNote,
    Tool::SaveTripExpense,
    Tool::LogRoutine,
    Tool::RecordGoalCheckin,
    Tool::ClipReaderUrl,
    Tool::SaveCatalogEntry,
    Tool::ReviewFsrsCard,
    Tool::UpdateReviewCard,
    Tool::SetBookingStatus,
];

impl Tool {
    /// The tool called `name`.
    pub(in crate::api::mcp) fn named(name: &str) -> Option<Self> {
        TOOLS.into_iter().find(|tool| tool.name() == name)
    }

    /// What it is called.
    pub(in crate::api::mcp) fn name(self) -> &'static str {
        match self {
            Self::ListWorkspaces => "list_workspaces",
            Self::GetWorkspaceOverview => "get_workspace_overview",
            Self::FindPeople => "find_people",
            Self::SearchWorkspace => "search_workspace",
            Self::ListCards => "list_cards",
            Self::GetItem => "get_item",
            Self::GetOutline => "get_outline",
            Self::ListComments => "list_comments",
            Self::ListActivity => "list_activity",
            Self::ListFiles => "list_files",
            Self::GetFileText => "get_file_text",
            Self::GetToday => "get_today",
            Self::ListTimeEntries => "list_time_entries",
            Self::ListUnitReviews => "list_unit_reviews",
            Self::ListDueReviewCards => "list_due_review_cards",
            Self::GetStudyUnitLinks => "get_study_unit_links",
            Self::ListAutomations => "list_automations",
            Self::PaperSearch => "paper_search",
            Self::PaperReadPages => "paper_read_pages",
            Self::PaperSimilar => "paper_similar",
            Self::ListJournals => "list_journals",
            Self::ListJournalEntries => "list_journal_entries",
            Self::GetJournalEntry => "get_journal_entry",
            Self::SaveCard => "save_card",
            Self::SaveCards => "save_cards",
            Self::SavePageOrUnit => "save_page_or_unit",
            Self::PostComment => "post_comment",
            Self::SaveTimeEntry => "save_time_entry",
            Self::DeleteTimeEntry => "delete_time_entry",
            Self::RecordUnitReview => "record_unit_review",
            Self::CreateReviewCard => "create_review_card",
            Self::SetAutomationEnabled => "set_automation_enabled",
            Self::PaperIngestIdentifier => "paper_ingest_identifier",
            Self::PaperResolveCitations => "paper_resolve_citations",
            Self::PaperExportBibliography => "paper_export_bibliography",
            Self::CreateJournalEntry => "create_journal_entry",
            Self::UpdateJournalEntry => "update_journal_entry",
            Self::ListTrips => "list_trips",
            Self::GetTrip => "get_trip",
            Self::ListRoutines => "list_routines",
            Self::ListGoals => "list_goals",
            Self::ListReaderItems => "list_reader_items",
            Self::ListCatalogEntries => "list_catalog_entries",
            Self::SaveTripNote => "save_trip_note",
            Self::SaveTripExpense => "save_trip_expense",
            Self::LogRoutine => "log_routine",
            Self::RecordGoalCheckin => "record_goal_checkin",
            Self::ClipReaderUrl => "clip_reader_url",
            Self::SaveCatalogEntry => "save_catalog_entry",
            Self::GetBoardInsights => "get_board_insights",
            Self::ListMyWork => "list_my_work",
            Self::ListBoardViews => "list_board_views",
            Self::ListBoardForms => "list_board_forms",
            Self::ListPageBacklinks => "list_page_backlinks",
            Self::ListUnlinkedMentions => "list_unlinked_mentions",
            Self::GetWorkspaceGraph => "get_workspace_graph",
            Self::ListPageRevisions => "list_page_revisions",
            Self::GetTimeSummary => "get_time_summary",
            Self::GetActiveTimer => "get_active_timer",
            Self::GetFsrsStats => "get_fsrs_stats",
            Self::ListCalendarEvents => "list_calendar_events",
            Self::ListBookingLinks => "list_booking_links",
            Self::ListBookings => "list_bookings",
            Self::ReviewFsrsCard => "review_fsrs_card",
            Self::UpdateReviewCard => "update_review_card",
            Self::SetBookingStatus => "set_booking_status",
        }
    }

    /// The scope of the token it needs.
    pub(in crate::api::mcp) fn scope(self) -> ApiTokenScope {
        match self {
            Self::SaveCard
            | Self::SaveCards
            | Self::SavePageOrUnit
            | Self::PostComment
            | Self::SaveTimeEntry
            | Self::DeleteTimeEntry
            | Self::RecordUnitReview
            | Self::CreateReviewCard
            | Self::SetAutomationEnabled
            | Self::PaperIngestIdentifier
            | Self::CreateJournalEntry
            | Self::UpdateJournalEntry
            | Self::SaveTripNote
            | Self::SaveTripExpense
            | Self::LogRoutine
            | Self::RecordGoalCheckin
            | Self::ClipReaderUrl
            | Self::SaveCatalogEntry
            | Self::ReviewFsrsCard
            | Self::UpdateReviewCard
            | Self::SetBookingStatus => ApiTokenScope::Write,
            _ => ApiTokenScope::Read,
        }
    }
}
