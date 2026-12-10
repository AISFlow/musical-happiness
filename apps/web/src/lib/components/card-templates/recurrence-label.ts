/**
 * Localized badge text for a card template's recurring schedule.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { TemplateRecurrence } from '$lib/logic/card-template-pattern.ts';

const WEEKDAY_LABELS: Record<number, () => string> = {
  1: m.card_template_weekday_1,
  2: m.card_template_weekday_2,
  3: m.card_template_weekday_3,
  4: m.card_template_weekday_4,
  5: m.card_template_weekday_5,
  6: m.card_template_weekday_6,
  7: m.card_template_weekday_7,
};

/** Returns the localized weekday label (`월` / `Mon`) for ISO weekday `1..7`. */
export function weekdayLabel(day: number): string {
  return (WEEKDAY_LABELS[day] ?? m.card_template_weekday_1)();
}

/** Concise recurring schedule summary shown on template menu & list pills. */
export function recurrenceBadgeText(rec: TemplateRecurrence): string {
  if (rec.kind === 'daily') {
    return m.card_template_recurrence_badge_daily({ time: rec.time });
  }
  if (rec.kind === 'weekly') {
    return m.card_template_recurrence_badge_weekly({
      day: weekdayLabel(rec.day ?? 1),
      time: rec.time,
    });
  }
  return m.card_template_recurrence_badge_monthly({
    day: rec.day ?? 1,
    time: rec.time,
  });
}
