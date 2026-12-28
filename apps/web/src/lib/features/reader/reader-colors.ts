/** What each colour of a highlight is called. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { HighlightColor } from '$lib/state/reader-types.ts';

export const COLOR_NAMES: Readonly<Record<HighlightColor, () => string>> = {
  yellow: m.reader_color_yellow,
  green: m.reader_color_green,
  blue: m.reader_color_blue,
  pink: m.reader_color_pink,
};
