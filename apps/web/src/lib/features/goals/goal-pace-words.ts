/** The words of a goal's pace, of its rates and of the check-in drafted from them. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { GoalPace, PaceState } from '$lib/logic/goal-forecast.ts';
import type { DraftWords } from '$lib/logic/goal-rollup.ts';
import { keyResultFigure, wholePercent } from '$lib/logic/goal-view.ts';

export const PACE_LABELS: Record<PaceState, () => string> = {
  on_track: m.goal_pace_on_track,
  at_risk: m.goal_pace_at_risk,
  behind: m.goal_pace_behind,
  completed: m.goal_pace_completed,
  no_window: m.goal_pace_no_window,
};

/** The days a goal has left, for one that is not done; none where it is due on no day. */
export function leftText({ state, deadline }: GoalPace): string | undefined {
  if (state === 'completed' || !deadline) return undefined;
  const { daysLeft } = deadline;
  return daysLeft > 0 ? m.goal_pace_left({ days: daysLeft }) : m.goal_pace_past_due();
}

/** Points of progress to a tenth; `signed` where they tell a change. */
export function pointsText(points: number, locale: string, signed = false): string {
  return new Intl.NumberFormat(locale, {
    maximumFractionDigits: 1,
    signDisplay: signed ? 'exceptZero' : 'auto',
  }).format(points);
}

export function elapsedText(progress: number, elapsed: number): string {
  return m.goal_pace_elapsed({
    elapsed: wholePercent(elapsed),
    progress: wholePercent(progress),
  });
}

export function draftWords(locale: string): DraftWords {
  return {
    progress: (percent, gained) =>
      gained === undefined
        ? m.goal_draft_progress({ percent })
        : m.goal_draft_gained({ percent, points: pointsText(gained, locale, true) }),
    pace: ({ state, elapsed, deadline }) =>
      m.goal_draft_pace({
        state: PACE_LABELS[state](),
        elapsed: wholePercent(elapsed ?? 0),
        days: deadline?.daysLeft ?? 0,
      }),
    keyResult: (kr) => `${kr.title}: ${keyResultFigure(kr, locale)}`,
    linked: ({ done, total, overdue }) => m.goal_draft_linked({ done, total, count: overdue }),
  };
}
