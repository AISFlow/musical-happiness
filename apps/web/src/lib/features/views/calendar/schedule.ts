/** The cards of a calendar or a Gantt chart as the text its "Copy schedule" copies. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { Days } from '$lib/logic/dependencies.ts';
import { scheduleMarkdown, spansWithin } from '$lib/logic/view-schedule.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import type { Placed } from './placed.ts';

/** A schedule ready to copy, and how many cards are on it. */
export interface ScheduleCopy {
  text: string;
  count: number;
}

/** The cards of `placed` with a day in `window`, of those `shows` says the view draws. */
export function scheduleOf(
  board: BoardStore,
  view: BoardView,
  placed: Placed,
  window: Days,
  today: CalendarDate,
  shows: (cardId: string) => boolean = () => true,
): ScheduleCopy {
  const items = spansWithin(placed.spans, window).flatMap((span) => {
    const card = shows(span.id) ? placed.card(span.id) : undefined;
    if (!card) return [];
    return [{ ...span, title: placed.title(card), time: placed.time(card) }];
  });
  const text = scheduleMarkdown({
    subject: [
      board.board?.title || m['Sidebar.untitled-board'](),
      view.title || m['Sidebar.untitled-view'](),
    ],
    window,
    items,
    locale: placed.locale,
    today,
    words: {
      none: m.calendar_schedule_none(),
      at: (day, time) => m.calendar_schedule_at({ day, time }),
    },
  });
  return { text, count: items.length };
}
