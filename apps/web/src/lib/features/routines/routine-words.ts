/** The names of the routines' hues, for a screen reader and a swatch's tip. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { RoutineColor } from '$lib/state/routine-types.ts';

export const COLOR_NAMES: Record<RoutineColor, () => string> = {
  green: m.routine_color_green,
  teal: m.routine_color_teal,
  blue: m.routine_color_blue,
  violet: m.routine_color_violet,
  rose: m.routine_color_rose,
  amber: m.routine_color_amber,
  slate: m.routine_color_slate,
};
