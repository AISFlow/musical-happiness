/** A board that the goals of the tests count the cards of, and its cards. */
import { expect, vi } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';

export const DAY = { today: '2026-12-06' as CalendarDate, timeZone: 'Asia/Seoul' };
export const BOARD = {
  id: 'b1',
  title: 'Secret launch',
  kind: 'board',
  visibility: 'open',
  doneWhen: { kind: 'checkbox', propertyId: 'ok' },
  dueDatePropertyId: 'due',
  cardProperties: [
    { id: 'ok', name: 'Done', type: 'checkbox', options: [] },
    { id: 'due', name: 'Due', type: 'date', options: [] },
  ],
  permissions: { canEdit: false },
};

export const card = (due: string, done = false) => ({
  id: due,
  title: 'One',
  fields: { properties: { due: { from: due }, ...(done && { ok: 'true' }) } },
});
export const CARDS = [card('2026-12-01'), card('2026-12-20'), card('2026-12-02', true)];

/** The cards of the boards answered by hand: each asking is answered by its turn in `answers`. */
export function byHand() {
  const answers: ((cards: typeof CARDS) => void)[] = [];
  const bounds: { limit: number; signal: AbortSignal }[] = [];
  const cards = (_id: string, bound: { limit: number; signal: AbortSignal }) => {
    bounds.push(bound);
    return new Promise<typeof CARDS>((resolve) => answers.push(resolve));
  };
  const asked = (times: number) =>
    vi.waitFor(() => {
      expect(answers).toHaveLength(times);
    });
  return { answers, asked, bounds, cards };
}
