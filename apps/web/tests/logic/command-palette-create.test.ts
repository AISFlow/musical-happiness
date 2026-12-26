/**
 * What the palette makes: where each thing can go (never a diary, a template,
 * something deleted or of another workspace), what is missing of a draft, and
 * the values a card and an expense are written with.
 */
import { describe, expect, it } from 'vitest';

import { MAX_BODY_BYTES, MAX_NODES, storedSize } from '$lib/editor/schema.ts';
import {
  CREATE_KINDS,
  EMPTY_DRAFT,
  NOTE_MAX_CHARS,
  NOTE_MAX_LINES,
  cardValues,
  createTargets,
  draftProblem,
  expenseDay,
  expenseOf,
} from '$lib/logic/command-palette-create.ts';
import {
  createBoard,
  type Container,
  type ContainerKind,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';

const container = (id: string, kind: ContainerKind, more: Partial<Container> = {}): Container => ({
  ...createBoard(),
  id,
  kind,
  workspaceId: 'w',
  title: id,
  ...more,
});
const at = { workspaceId: 'w', shownId: undefined };
const draft = (more: Partial<typeof EMPTY_DRAFT>) => ({ ...EMPTY_DRAFT, ...more });
const date = (id: string): PropertyTemplate => ({ id, name: id, type: 'date', options: [] });

describe('where a new thing can go', () => {
  const all = [
    container('board', 'board'),
    container('wiki', 'wiki'),
    container('journal', 'journal'),
    container('trip', 'trip'),
    container('course', 'course'),
    container('diary', 'diary'),
  ];

  it('is a container of its kind, and never a diary', () => {
    const targets = CREATE_KINDS.map((kind) => createTargets(kind, all, at).map(({ id }) => id));
    expect(targets).toEqual([['board'], ['wiki'], ['journal'], ['trip']]);
    // Shown on the page, a diary is still offered for nothing.
    for (const kind of CREATE_KINDS) {
      const ids = createTargets(kind, all, { ...at, shownId: 'diary' }).map(({ id }) => id);
      expect(ids).not.toContain('diary');
    }
  });

  it('is no template, nothing deleted, and nothing of another workspace', () => {
    const others = [
      container('template', 'board', { isTemplate: true }),
      container('deleted', 'board', { deletedAt: 1 }),
      container('elsewhere', 'board', { workspaceId: 'other' }),
      container('here', 'board'),
    ];
    expect(createTargets('card', others, at).map(({ id }) => id)).toEqual(['here']);
    expect(createTargets('card', others, { ...at, workspaceId: undefined })).toEqual([]);
  });

  it('is the one shown first, each once, the rest in their order', () => {
    const boards = ['a', 'b', 'c', 'a'].map((id) => container(id, 'board'));
    const ids = createTargets('card', boards, { ...at, shownId: 'c' }).map(({ id }) => id);
    expect(ids).toEqual(['c', 'a', 'b']);
  });
});

describe('what is missing of a draft', () => {
  it.each([
    ['card', {}, 'title'],
    ['card', { title: '   ' }, 'title'],
    ['card', { title: 'A' }, undefined],
    ['card', { title: 'A', date: '2026-02-30' }, 'date'],
    ['page', {}, 'title'],
    ['page', { title: 'A' }, undefined],
    ['journal_entry', {}, 'entry'],
    ['journal_entry', { note: 'A' }, undefined],
    ['journal_entry', { title: 'A' }, undefined],
    ['expense', { title: 'A', amount: '1', date: '2026-01-02' }, 'currency'],
    ['expense', { title: 'A', amount: 'x', currency: 'usd', date: '2026-01-02' }, 'amount'],
    // Won has no smaller unit.
    ['expense', { title: 'A', amount: '1.5', currency: 'KRW', date: '2026-01-02' }, 'amount'],
    ['expense', { title: 'A', amount: '1.5', currency: 'usd' }, 'date'],
    ['expense', { title: 'A', amount: '1.5', currency: 'usd', date: '2026-01-02' }, undefined],
  ] as const)('of a %s with %j is %s', (kind, typed, problem) => {
    expect(draftProblem(kind, draft(typed))).toBe(problem);
  });
});

describe('a note as long as a body may be', () => {
  const lines = (count: number): string => Array.from({ length: count }, () => 'x').join('\n');

  it.each([
    ['as many lines as there is room for', lines(NOTE_MAX_LINES), undefined],
    ['blank lines besides, which are left out', `${lines(NOTE_MAX_LINES)}\n\n \n`, undefined],
    ['a line more', lines(NOTE_MAX_LINES + 1), 'note'],
    ['as much text as there is room for', 'x'.repeat(NOTE_MAX_CHARS), undefined],
    ['a character more', 'x'.repeat(NOTE_MAX_CHARS + 1), 'note'],
  ])('has %s', (_, note, problem) => {
    expect(draftProblem('journal_entry', draft({ note }))).toBe(problem);
  });

  it('fits in a body the server stores, by its nodes and its bytes', () => {
    // The document, and a paragraph and its text for each line.
    expect(1 + 2 * NOTE_MAX_LINES).toBeLessThanOrEqual(MAX_NODES);
    expect(1 + 2 * (NOTE_MAX_LINES + 1)).toBeGreaterThan(MAX_NODES);
    // Of the scripts of one unit a character, Hangul takes the most bytes: three.
    const line = '가'.repeat(Math.ceil(NOTE_MAX_CHARS / NOTE_MAX_LINES));
    const paragraph = { type: 'paragraph', content: [{ type: 'text', text: line }] };
    expect((storedSize(paragraph) + 1) * NOTE_MAX_LINES).toBeLessThan(MAX_BODY_BYTES);
  });
});

describe('what is written', () => {
  it('has the due date in the property the board is due by', () => {
    const board = container('b', 'board', {
      cardProperties: [date('start'), date('due')],
      dueDatePropertyId: 'due',
    });
    expect(cardValues(board, draft({ date: '2026-03-04' }))).toEqual({
      due: { from: '2026-03-04' },
    });
    expect(cardValues(board, draft({}))).toEqual({});
  });

  it('has no due date on a board without a date property', () => {
    const board = container('b', 'board', { cardProperties: [] });
    expect(cardValues(board, draft({ date: '2026-03-04' }))).toEqual({});
  });

  it('has the amount in the smallest unit of the currency, its code in capitals', () => {
    const typed = draft({
      title: ' Lunch ',
      amount: '1,234.5',
      currency: 'usd ',
      date: '2026-01-02',
    });
    expect(expenseOf(typed)).toEqual({
      title: 'Lunch',
      amountMinor: 123_450,
      currency: 'USD',
      expenseDate: '2026-01-02',
    });
    expect(expenseOf({ ...typed, title: '' })).toBeUndefined();
  });

  it('starts an expense today while the trip is under way, else on its first day', () => {
    const trip = { startDate: '2026-05-01', endDate: '2026-05-09' };
    expect(expenseDay(trip, '2026-05-03')).toBe('2026-05-03');
    expect(expenseDay(trip, '2026-04-01')).toBe('2026-05-01');
    expect(expenseDay({}, '2026-04-01')).toBe('2026-04-01');
  });
});
