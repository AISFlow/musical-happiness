//! What the tools that plan, sum up and look across a workspace do, as the agent is told.

use super::Tool;

impl Tool {
    /// The description of a tool of a workspace's boards, notes, time, study and bookings
    /// as a whole.
    pub(super) fn planning_description(self) -> &'static str {
        match self {
            Self::GetBoardInsights => {
                "The numbers of a board: how many cards are completed, open, overdue, due soon, \
                 undated and given to nobody; the cards of each option of its select properties \
                 (byProperty: its status, its priority) and of each person (byAssignee; find_people \
                 names them). Card templates are not counted."
            }
            Self::ListMyWork => {
                "The incomplete cards given to the caller across the boards they read, the longest \
                 overdue first, then those due within daysAhead. A card without a due date is not \
                 here: list_cards finds it by assigneeId."
            }
            Self::ListBoardViews => {
                "The views of a board (viewType, sort, filters and groups in fields) with the \
                 properties its cards take, its due date property and when a card is done."
            }
            Self::ListBoardForms => {
                "The intake forms of a board the caller administers: what each asks, by which \
                 earlier answers a field is shown (conditions, conditionMode), whether it is open \
                 (enabled) and how many cards it took. Their public addresses are not told."
            }
            Self::ListPageBacklinks => {
                "The pages, cards and units whose body or comments link to a page, card or unit, the \
                 oldest first, of what the caller reads. Never a diary."
            }
            Self::ListUnlinkedMentions => {
                "The texts that name a page, card or unit by its title or another name without a link \
                 to it, with the words around (snippet): at most 50, the one changed last first."
            }
            Self::GetWorkspaceGraph => {
                "What links what in the workspace: nodes (containers and what is on them, the most \
                 linked first) and edges, whole, of one container (containerId) or around one item \
                 (focusId, depth). Never a diary; not in a person's own space (404)."
            }
            Self::ListPageRevisions => {
                "The versions kept of a wiki page's body, the newest first: when (keptAt), who wrote \
                 it (editors; find_people names them), and why it was kept (cause: auto, manual, \
                 restored or agent, with the token's name). Without their bodies."
            }
            Self::GetTimeSummary => {
                "The caller's own logged time in a window of at most 92 days, of each entry the part \
                 in it: in all, by kind, by board or course, by card or unit, and by day. Nobody \
                 else's time is told. A running timer counts once it is stopped."
            }
            Self::GetActiveTimer => {
                "The caller's running timer, if it runs in this workspace (entry, or null), and for \
                 how many minutes."
            }
            Self::GetFsrsStats => {
                "How many review cards the caller has in the workspace and how many are due, whether \
                 the plan has them (canUseFsrs), and how many are new, learning, in review or \
                 relearning (counted), of all or of one deck."
            }
            Self::ListCalendarEvents => {
                "What is dated in the workspace within at most 92 days, the earliest first: the \
                 caller's incomplete cards over the days they are due, course meetings and exams, \
                 their pending reviews (of a unit: unitId) and planned units, trips, and what was \
                 booked through their links. Never a diary; not in a person's own space (404)."
            }
            Self::ListBookingLinks => {
                "The booking pages (office hours) the caller hosts: title, weekly windows, slot \
                 length and whether each is open (enabled). Their public addresses are not told. Not \
                 in a person's own space (404)."
            }
            Self::ListBookings => {
                "What was booked through the caller's links, the latest first: when, the guest's name \
                 and note, and the card it became. The guest's email (guestEmail) is left out of \
                 these records. Not in a person's own space (404)."
            }
            Self::ReviewFsrsCard => {
                "Record how well the caller recalled a review card of theirs (again, hard, good or \
                 easy), which schedules it anew. Rate only what the person answered. Requires \
                 can_use_fsrs when entitlements are enabled."
            }
            Self::UpdateReviewCard => {
                "Change the front, back, cloze index or tags (all of them) of a review card of the \
                 caller's; its schedule stays. Requires can_use_fsrs when entitlements are enabled."
            }
            Self::SetBookingStatus => {
                "Cancel a booking of a link of the caller's: its time is free again, and the card it \
                 became stays. It cannot be undone, and a booking needs no confirming: it holds its \
                 time from when it is made."
            }
            _ => unreachable!("every other tool is described in catalog.rs or records.rs"),
        }
    }
}
