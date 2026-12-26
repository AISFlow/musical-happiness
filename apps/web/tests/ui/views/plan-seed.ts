/**
 * A small plan with a view of each kind, for the tests of what the views add
 * around their cards, and a clipboard that keeps what is copied to it.
 */
import { vi } from 'vitest';

import type { SeedTemplate } from '$lib/state/memory/seed.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

const FIELDS = {
  visibleGroups: ['todo', 'done'],
  hiddenGroups: [],
  sort: [],
  filter: { operation: 'and', filters: [] },
};

const card = (id: string, title: string, order: string, properties: Record<string, unknown>) => ({
  id,
  title,
  fields: { icon: '', isTemplate: false, order, properties },
  body: null,
});

/** Three cards: two to do in December 2026 and one done in January 2027. */
export const PLAN = {
  key: 'plan',
  onboarding: false,
  board: {
    id: 'plan',
    title: 'Plan',
    description: '',
    icon: '',
    showDescription: false,
    cardProperties: [
      {
        id: 'status',
        name: 'Status',
        type: 'select',
        options: [
          { id: 'todo', label: 'To do', color: 'blue' },
          { id: 'done', label: 'Done', color: 'green' },
        ],
      },
      { id: 'hours', name: 'Hours', type: 'number', options: [] },
      { id: 'ready', name: 'Ready', type: 'checkbox', options: [] },
      { id: 'due', name: 'Due', type: 'date', options: [] },
      { id: 'after', name: 'After', type: 'relation', options: [] },
      {
        id: 'stage',
        name: 'Stage',
        type: 'select',
        options: [{ id: 'early', label: 'Early', color: 'gray' }],
      },
    ],
  },
  views: [
    {
      id: 'table',
      title: 'Table',
      fields: { ...FIELDS, viewType: 'table', shownProperties: ['status', 'hours', 'ready'] },
    },
    { id: 'board', title: 'Board', fields: { ...FIELDS, viewType: 'board', groupBy: 'status' } },
    {
      id: 'calendar',
      title: 'Calendar',
      fields: { ...FIELDS, viewType: 'calendar', dateProperty: 'due' },
    },
    {
      id: 'gantt',
      title: 'Gantt',
      fields: { ...FIELDS, viewType: 'gantt', dateProperty: 'due', dependencyPropertyId: 'after' },
    },
  ],
  cards: [
    card('c1', 'Alpha', 'V', {
      status: 'todo',
      hours: '3',
      ready: 'true',
      due: { from: '2026-12-14', to: '2026-12-18' },
    }),
    card('c2', '=1+1 | Beta', 'W', { status: 'todo', hours: '5', due: { from: '2026-12-16' } }),
    card('c3', 'Gamma', 'X', { status: 'done', due: { from: '2027-01-20' } }),
  ],
  files: [],
} as unknown as SeedTemplate;

export function viewCalled(board: BoardStore, title: string): BoardView {
  const view = board.views.find((each) => each.title === title);
  if (!view) throw new Error(`no view "${title}"`);
  return view;
}

export function cardCalled(board: BoardStore, title: string): Card {
  const found = board.cards.find((each) => each.title === title);
  if (!found) throw new Error(`no card "${title}"`);
  return found;
}

/** Puts a clipboard in the browser that takes a text, or refuses it; gone with `vi.unstubAllGlobals`. */
export function fakeClipboard(refuses = false) {
  const writeText = vi.fn((_text: string) =>
    refuses ? Promise.reject(new DOMException('no', 'NotAllowedError')) : Promise.resolve(),
  );
  vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText } } }));
  return writeText;
}
