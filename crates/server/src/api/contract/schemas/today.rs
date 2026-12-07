//! The schemas of the Today hub for the OpenAPI contract document.

use super::Members;

/// The Today hub, of one workspace and of the account, and its sections.
pub(in crate::api::contract) const TODAY: &[(&str, Members)] = &[
    ("AccountToday", Members::All),
    ("WorkspaceToday", Members::All),
    ("TodayWorkspaceMeta", Members::All),
    (
        "TodayCardItem",
        Members::AllBut(&["cardNumber", "dueAtMillis", "recurrence"]),
    ),
    ("TodayUnitEntry", Members::All),
    ("TodayReviewEntry", Members::All),
    ("TodayMeetingItem", Members::AllBut(&["endsAt"])),
    (
        "TodayTripStopSummary",
        Members::AllBut(&["arriveTime", "departTime"]),
    ),
    ("TodayTripCheckinSummary", Members::All),
    ("TodayTripItem", Members::All),
    ("TodayTripCancelWarning", Members::All),
    ("TodayGoalCheckin", Members::All),
];
