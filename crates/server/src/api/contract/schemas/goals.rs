//! The schemas of goals, their key results and check-ins for the OpenAPI contract
//! document.

use super::Members;

/// Goals (OKR): what the server answers with and what it is sent.
pub(in crate::api::contract) const GOALS: &[(&str, Members)] = &[
    ("GoalStatus", Members::AsWritten),
    ("CheckinStatus", Members::AsWritten),
    ("KeyResultSource", Members::AsWritten),
    ("Goal", Members::All),
    ("KeyResultView", Members::All),
    ("GoalCheckin", Members::All),
    ("GoalView", Members::All),
    ("GoalList", Members::All),
    ("GoalProgressPoint", Members::All),
    ("GoalDetail", Members::All),
    ("GoalCheckinPage", Members::All),
    ("PostedGoalCheckin", Members::All),
    ("CreateGoal", Members::Only(&["title"])),
    ("PatchGoal", Members::Only(&[])),
    ("CreateKeyResult", Members::Only(&["title"])),
    ("PatchKeyResult", Members::Only(&[])),
    ("CreateGoalCheckin", Members::Only(&["status"])),
];
