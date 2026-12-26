/** The words a review is written in, in the reader's language and clock. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { displayDay } from '$lib/logic/format.ts';
import type { CheckinStatus } from '$lib/logic/goal-wire.ts';
import { formatPeriodHeading, type TimeEntryKind } from '$lib/logic/time.ts';
import type { ReviewWords } from '$lib/logic/weekly-review-markdown.ts';
import type { ReviewPeriod, ReviewSpan } from '$lib/logic/weekly-review-period.ts';

import { minutesText } from './plan-text.ts';

const MINUTE_MS = 60_000;

export function periodName(period: ReviewPeriod): string {
  switch (period) {
    case 'thisWeek':
      return m.review_this_week();
    case 'lastWeek':
      return m.review_last_week();
    case 'thisMonth':
      return m.review_this_month();
    case 'lastMonth':
      return m.review_last_month();
  }
}

/** `Weekly review: Dec 21 – 27, 2026`. */
export function reviewTitle(span: ReviewSpan, locale: string, timeZone: string): string {
  const { firstDay, lastDay, length } = span;
  const period = formatPeriodHeading(firstDay, lastDay, length, locale, timeZone);
  return length === 'week' ? m.review_title_week({ period }) : m.review_title_month({ period });
}

function kindName(kind: TimeEntryKind): string {
  switch (kind) {
    case 'lecture':
      return m.time_kind_lecture();
    case 'study':
      return m.time_kind_study();
    case 'work':
      return m.time_kind_work();
    case 'other':
      return m.time_kind_other();
  }
}

function goalStatus(status: CheckinStatus): string {
  switch (status) {
    case 'on_track':
      return m.goals_status_on_track();
    case 'at_risk':
      return m.goals_status_at_risk();
    case 'off_track':
      return m.goals_status_off_track();
    case 'achieved':
      return m.goals_status_achieved();
  }
}

export function reviewWords(locale: string): ReviewWords {
  return {
    cards: m.review_cards(),
    completed: (count) => m.review_completed({ count }),
    overdue: (count) => m.review_overdue({ count }),
    due: (day) => m.review_due({ day }),
    undated: (count) => m.review_undated({ count }),
    boardsLeftOut: (count) => m.review_boards_left_out({ count }),
    boardsUnread: (count) => m.review_boards_unread({ count }),
    time: m.review_time(),
    total: (duration) => m.review_time_total({ duration }),
    duration: (ms) => minutesText(Math.round(ms / MINUTE_MS)),
    kind: kindName,
    routines: m.review_routines(),
    routine: ({ doneDays, targetDays, percent, streakWeeks }) =>
      streakWeeks > 0
        ? m.review_routine_streak({
            done: doneDays,
            target: targetDays,
            percent,
            weeks: streakWeeks,
          })
        : m.review_routine({ done: doneDays, target: targetDays, percent }),
    goals: m.review_goals(),
    goal: (status, percent) => m.review_goal({ status: goalStatus(status), percent }),
    gained: (points) => m.review_goal_gained({ points }),
    goalsLeftOut: (count) => m.review_goals_left_out({ count }),
    learning: m.review_learning(),
    flashcards: (count) => m.review_flashcards({ count }),
    reading: (count) => m.review_reading({ count }),
    nothing: m.review_nothing(),
    parts: {
      completed: m.review_part_completed(),
      overdue: m.review_part_overdue(),
      time: m.review_time(),
      routines: m.review_routines(),
      goals: m.review_goals(),
      flashcards: m.review_part_flashcards(),
      reading: m.review_part_reading(),
    },
    notRead: (part) => m.review_not_read({ part }),
    notCounted: (part) => m.review_not_counted({ part }),
    untitled: m.today_plan_untitled(),
    reflection: m.review_reflection(),
    prompts: [m.review_prompt_well(), m.review_prompt_change(), m.review_prompt_next()],
    day: (day) => displayDay(day as CalendarDate, locale),
  };
}
