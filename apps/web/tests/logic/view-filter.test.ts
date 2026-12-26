/**
 * Whether a part of a filter narrows a view (logic/view-filter.ts), held against
 * what decides which cards a filter lets through (logic/filter.ts).
 */
import { describe, expect, it } from 'vitest';

import { applyFilterGroup } from '$lib/logic/filter.ts';
import { filterNarrows, type FilteredBoard } from '$lib/logic/view-filter.ts';
import {
  createCard,
  setCardProperty,
  type Card,
  type FilterClause,
  type FilterGroup,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';

const templates: PropertyTemplate[] = [
  { id: 'status', name: 'Status', type: 'select', options: [] },
  { id: 'due', name: 'Due', type: 'date', options: [] },
  { id: 'note', name: 'Note', type: 'text', options: [] },
];
const board: FilteredBoard = {
  templates,
  doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
  timeZone: 'Asia/Seoul',
};

function card(title: string, values: Record<string, PropertyValue>): Card {
  const made = createCard();
  made.id = title;
  made.title = title;
  for (const [id, value] of Object.entries(values)) setCardProperty(made, id, value);
  return made;
}
/** Between them they fail every condition below that can be failed. */
const cards = [
  card('Alpha', { status: 'todo', note: 'x', due: { from: '2020-01-01' } }),
  card('Beta', { status: 'done', note: 'y', due: { from: '2040-01-01' } }),
  card('Alpha y', {}),
];

const clause = (propertyId: string, condition: string, ...values: string[]): FilterClause =>
  ({ propertyId, condition, values }) as FilterClause;
const group = (operation: 'and' | 'or', ...filters: FilterGroup['filters']): FilterGroup => ({
  operation,
  filters,
});
const BLANK = clause('title', 'contains');
const ALPHA = clause('title', 'contains', 'Alpha');

describe('a part of a filter', () => {
  it.each<[string, FilterClause | FilterGroup, boolean]>([
    ['text', ALPHA, true],
    ['text still to be typed', BLANK, false],
    ['no option chosen', clause('status', 'includes'), false],
    ['an option', clause('status', 'includes', 'todo'), true],
    ['an option left out', clause('status', 'notIncludes', 'todo'), true],
    ['a value being there', clause('due', 'isSet'), true],
    ['a day', clause('due', 'is', '2026-12-16'), true],
    ['a day that is none', clause('due', 'isBefore', 'soon'), false],
    ['a period', clause('due', 'isWithin', 'thisWeek'), true],
    ['a period that is none', clause('due', 'isWithin', 'someday'), false],
    ['a period of a text', clause('note', 'isWithin', 'thisWeek'), false],
    ['done, by the rule of the board', clause('done', 'isNotSet'), true],
    ['a group without conditions', group('and'), false],
    ['all of: one of them blank', group('and', ALPHA, BLANK), true],
    ['any of: one of them blank', group('or', ALPHA, BLANK), false],
    ['any of: a blank one deeper', group('or', ALPHA, group('and', BLANK)), false],
  ])('%s', (_, part, narrows) => {
    expect(filterNarrows(part, board)).toBe(narrows);
    const context = { timeZone: board.timeZone, doneWhen: board.doneWhen };
    const left = applyFilterGroup(group('and', part), templates, cards, context);
    expect(left.length < cards.length).toBe(narrows);
  });

  it('done, on a board that has no rule of it', () => {
    expect(filterNarrows(clause('done', 'isSet'), { ...board, doneWhen: null })).toBe(false);
  });
});
