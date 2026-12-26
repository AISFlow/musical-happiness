/** The words of the plan of the day and of what is in it. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PlanItem } from '$lib/logic/today-plan-items.ts';
import type { DayPart, PlanKind } from '$lib/logic/today-time-blocks.ts';

/** `2h 15m` of a number of minutes. */
export function minutesText(total: number): string {
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (hours > 0 && minutes > 0) return m.time_duration_hm({ hours, minutes });
  return hours > 0 ? m.time_duration_h({ hours }) : m.time_duration_m({ minutes });
}

export function partName(part: DayPart): string {
  switch (part) {
    case 'morning':
      return m.today_plan_morning();
    case 'afternoon':
      return m.today_plan_afternoon();
    case 'evening':
      return m.today_plan_evening();
  }
}

export function kindName(kind: PlanKind): string {
  switch (kind) {
    case 'card':
      return m.today_plan_kind_card();
    case 'unit':
      return m.today_plan_kind_unit();
    case 'review':
      return m.today_plan_kind_review();
    case 'meeting':
      return m.today_plan_kind_meeting();
    case 'routine':
      return m.today_plan_kind_routine();
  }
}

export const itemTitle = ({ title }: Pick<PlanItem, 'title'>): string =>
  title.trim() || m.today_plan_untitled();

/** A select of the hub's tools. */
export const SELECT_CLASS =
  'h-8 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-60 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch';
