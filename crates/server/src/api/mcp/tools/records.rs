//! What the tools of trips, routines, goals, the reader and the catalogs do, as the
//! agent is told.

use super::Tool;

impl Tool {
    /// The description of a tool of what a workspace keeps beside its boards, wikis,
    /// courses and journals.
    pub(super) fn record_description(self) -> &'static str {
        match self {
            Self::ListTrips => {
                "The trips of the workspace the caller reads, the newest first, a page at a time: \
                 title, dates (startDate, endDate), home currency, and how many notes and \
                 expenses each has."
            }
            Self::GetTrip => {
                "A trip read whole: its notes in order (sectionKind overview, day with its dayDate, \
                 or plan_b) with their bodies in Markdown (bodyMarkdown: one with bodyTruncated is \
                 read alone by noteId; compact leaves the bodies out), the places the notes name \
                 (places, the first of them with placesTruncated), 32 KiB of text in all, up to 8 \
                 of it for the places; the travelers, 200 expenses to a page, and the \
                 settlement in the home currency: what each traveler paid, owes and is owed \
                 (netHomeMinor), and the transfers that make them even."
            }
            Self::ListRoutines => {
                "The routines of the workspace with the caller's own record of them: what each \
                 counts (kind: check is done or not, metric is an amount in unit against \
                 targetValue), how many days a week it is meant for (targetDaysPerWeek), the \
                 streak in weeks (currentWeeklyStreak, bestWeeklyStreak), the days done this week \
                 and the logs of the latest days. Of the others, only how many take part (team)."
            }
            Self::ListGoals => {
                "The goals (OKR) of the workspace, optionally of a period or status or by words: \
                 each with its status, progress rolled up from its key results (progressPercent), \
                 the key results (current, start and target value; sourceKind says whether one is \
                 set by hand or read from a board or time entries), its latest check-in, and \
                 whether one is due (needsCheckin)."
            }
            Self::ListReaderItems => {
                "A page of what the workspace's reader keeps, clipped pages and feed items, the \
                 newest first: title, address, site, author, a summary (excerpt), whether it is \
                 read, starred or archived, its tags, and the passages people marked in it \
                 (highlights, with their notes). Not in a person's own space (404)."
            }
            Self::ListCatalogEntries => {
                "The collections of the workspace's catalog of places and things (dining, \
                 cafe_drink, book, film, exhibition, other) and a page of their entries, the latest \
                 visited first: rating in stars (0.5 to 5), oneLiner, memo (32 KiB in all; \
                 memoTruncated), visitedDate, tags and location."
            }
            Self::SaveTripNote => {
                "Change a note of a trip: its title, and its body, whole (bodyMarkdown, with readAt; \
                 refused while people type in it) or added to (appendMarkdown, which keeps what \
                 they type). Kept as a version by this token. Answers the note as it is then."
            }
            Self::SaveTripExpense => {
                "Record an expense of a trip, or change one by expenseId: title, date, category, \
                 amount (or amountMinor) and currency, who paid, and who shares it (splitMode, \
                 participants). Answers the expense and the settlement as it is then."
            }
            Self::LogRoutine => {
                "Write the caller's own day of a routine: done (a check), or how much (a metric's \
                 value), with a note; the value 0 takes the day away. A day written again is \
                 written over. Only today and the 13 days before it."
            }
            Self::RecordGoalCheckin => {
                "Post a check-in of a goal as the caller: its status, what moved, what is in the \
                 way and what comes next. The status becomes the goal's. With keyResultId and \
                 currentValue, a key result set by hand is set first, so that the progress the \
                 check-in keeps counts it. Not for an archived or dropped goal."
            }
            Self::ClipReaderUrl => {
                "Keep a public web page in the workspace's reader by its address: the server \
                 fetches it and answers its title, site, author, summary (excerpt) and reading \
                 time. One kept already is found and not fetched again (created is false). An \
                 address that is not public is refused. Not in a person's own space (404)."
            }
            Self::SaveCatalogEntry => {
                "Record an entry of a collection, or change one by entryId: title, rating in stars \
                 (0.5 to 5 in halves), oneLiner, memo, visitedDate, and where it is (locationText: \
                 a map link or coordinates, read offline). category only checks that the \
                 collection is of it: an entry has none of its own."
            }
            _ => unreachable!("every other tool is described in catalog.rs"),
        }
    }
}
