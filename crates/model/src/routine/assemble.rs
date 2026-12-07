//! How the rows a read of routines finds become what a member reads.

use std::collections::HashMap;

use super::{
    RoutineDay, RoutineLog, RoutineParticipant, RoutineReads, RoutineTeam, RoutineTeamDay,
    RoutineView, RoutineWindow, TodayRoutine, WeeklyStreak, is_done, monday_of, weekly_streak,
};
use crate::routine::Routine;

/// The views of the routines of `reads` for `user_id`, who may change any of them when
/// `may_edit_any` (an admin of the workspace, or the owner of the space) and otherwise
/// those they made.
pub fn routine_views(
    reads: RoutineReads,
    window: &RoutineWindow,
    user_id: &str,
    may_edit_any: bool,
) -> Vec<RoutineView> {
    let mut days: HashMap<String, Vec<RoutineDay>> = HashMap::new();
    for day in reads.days {
        days.entry(day.routine_id.clone()).or_default().push(day);
    }
    let mut weeks: HashMap<String, Vec<(String, u8)>> = HashMap::new();
    for week in reads.weeks {
        weeks
            .entry(week.routine_id)
            .or_default()
            .push((week.monday, week.done_days));
    }
    let team: HashMap<String, RoutineTeam> = reads
        .team
        .into_iter()
        .map(|count| {
            let team = RoutineTeam {
                participants: count.participants,
                checked_in_today: count.checked_in_today,
            };
            (count.routine_id, team)
        })
        .collect();
    reads
        .routines
        .into_iter()
        .map(|routine| {
            let own = days.remove(&routine.id).unwrap_or_default();
            let done = weeks.remove(&routine.id).unwrap_or_default();
            let streak = if routine.archived_at.is_some() {
                WeeklyStreak::default()
            } else {
                weekly_streak(&window.today, routine.target_days_per_week, &done)
                    .unwrap_or_default()
            };
            let can_edit = may_edit_any || routine.created_by.as_deref() == Some(user_id);
            let team = window.team_since.is_some().then(|| {
                team.get(&routine.id).copied().unwrap_or(RoutineTeam {
                    participants: 0,
                    checked_in_today: 0,
                })
            });
            let (logs, today_log) = split_days(own, window);
            let mut view = RoutineView::new(routine, can_edit, streak, logs);
            view.today_log = today_log;
            view.team = team;
            view
        })
        .collect()
}

fn split_days(
    days: Vec<RoutineDay>,
    window: &RoutineWindow,
) -> (Vec<RoutineLog>, Option<RoutineLog>) {
    let mut today = None;
    let mut logs = Vec::with_capacity(days.len());
    for day in days {
        let log = RoutineLog {
            date: day.date,
            value: day.value,
            note: day.note,
        };
        if log.date == window.today {
            today = Some(log.clone());
        }
        if window.from <= log.date && log.date <= window.to {
            logs.push(log);
        }
    }
    (logs, today)
}

/// A routine's view as Today shows it.
pub fn today_routine(view: RoutineView) -> TodayRoutine {
    TodayRoutine {
        today_value: view.today_log.map_or(0.0, |log| log.value),
        id: view.id,
        title: view.title,
        icon: view.icon,
        color: view.color,
        kind: view.kind,
        unit: view.unit,
        target_value: view.target_value,
        target_days_per_week: view.target_days_per_week,
        this_week_done: view.this_week_done,
        current_weekly_streak: view.current_weekly_streak,
    }
}

/// The team's rows of `routine` from its members' `days` (grouped by member, the most
/// recently active first), on `today`.
pub fn routine_participants(
    routine: &Routine,
    days: Vec<RoutineDay>,
    today: &str,
) -> Vec<RoutineParticipant> {
    let this_monday = monday_of(today).unwrap_or_default();
    let mut participants: Vec<RoutineParticipant> = Vec::new();
    for day in days {
        let done = is_done(routine.kind, routine.target_value, day.value);
        if participants
            .last()
            .is_none_or(|last| last.user_id != day.user_id)
        {
            participants.push(RoutineParticipant {
                user_id: day.user_id.clone(),
                this_week_done: 0,
                checked_in_today: false,
                days: Vec::new(),
            });
        }
        let Some(person) = participants.last_mut() else {
            continue;
        };
        if done && day.date >= this_monday {
            person.this_week_done = person.this_week_done.saturating_add(1);
        }
        if done && day.date == today {
            person.checked_in_today = true;
        }
        person.days.push(RoutineTeamDay {
            date: day.date,
            value: day.value,
        });
    }
    participants
}
