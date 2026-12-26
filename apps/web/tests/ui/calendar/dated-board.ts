/** The board the tests of the calendar's times stand on: Alpha due on a day, Beta at an hour. */
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { Regional } from '$lib/logic/regional.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';

import { openFirstBoard, setup, SMALL } from '../../state/support.ts';
import { at } from '../../support/zones.ts';

export const DUE: PropertyTemplate = { id: 'due', name: 'Due', type: 'date', options: [] };
export const day = (text: string): CalendarDate => text as CalendarDate;
export const SEOUL: Regional = { timeZone: 'Asia/Seoul', weekStart: 7, hourCycle: 'h23' };

export async function makeDatedBoard() {
  const template = structuredClone(SMALL);
  template.board.cardProperties.push(DUE);
  const [alpha, beta] = template.cards;
  if (!alpha || !beta) throw new Error('missing seed cards');
  alpha.fields.properties.due = { from: '2026-11-10' };
  beta.fields.properties.due = {
    from: at('Asia/Seoul', 2026, 11, 10, 9, 0),
    to: at('Asia/Seoul', 2026, 11, 10, 10, 30),
  };
  return openFirstBoard(setup([template]));
}
