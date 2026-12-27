/**
 * The reader's work: what each lens shows and counts, the day a card is due on for the reader,
 * the groups and orders of the list, and what each quick action writes.
 */
import { describe, expect, it } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import { claimOf, claimPatch, donePatch, duePatch } from '$lib/logic/my-work-actions.ts';
import { sortWork, workEntries } from '$lib/logic/my-work-list.ts';
import {
  dueWindow,
  filterWork,
  inLens,
  tallyWork,
  WORK_LENSES,
  workBoard,
  workItems,
  workReader,
  type WorkItem,
} from '$lib/logic/my-work.ts';
import {
  createCard,
  type Block,
  type Container,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';

const SEOUL = 'Asia/Seoul';
const TODAY = '2026-12-23' as CalendarDate;
/** Wednesday; the week from Monday ends on the 27th. */
const reader = workReader('me', TODAY, 1);

const property = (id: string, type: string, more: object = {}): PropertyTemplate =>
  ({ id, name: id, type, options: [], ...more }) as PropertyTemplate;
const option = (id: string, label = id) => ({ id, label, color: 'blue' });
const STATUS = property('status', 'select', {
  options: ['todo', 'doing', 'done'].map((id) => option(id)),
});
const BOARD = {
  id: 'b',
  title: 'Launch',
  kind: 'board',
  dueDatePropertyId: 'due',
  doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
  cardProperties: [
    STATUS,
    property('due', 'date'),
    property('owner', 'person'),
    property('team', 'multiPerson'),
  ],
} as unknown as Container;
const board = (change: object): Container => ({ ...BOARD, ...change });

let made = 0;
function item(
  properties: Record<string, PropertyValue> = {},
  { on = BOARD, zone = SEOUL, ...card }: { on?: Container; zone?: string } & Partial<Block> = {},
): WorkItem {
  made += 1;
  const block = { id: `c${made}`, title: `Card ${made}`, updatedAt: made, ...card, type: 'card' };
  const source = createCard({ ...block, fields: { properties } } as unknown as Block);
  const [one] = workItems(workBoard(on, true), [source], zone);
  if (!one) throw new Error('the card is a template');
  return one;
}
const due = (from: string | number, to?: string | number): PropertyValue => ({
  from,
  ...(to === undefined ? {} : { to }),
});
/** What a card is sent: these values set, or that one taken away. */
const set = (updatedProperties: Record<string, PropertyValue>) => ({ updatedProperties });
const unset = (id: string) => ({ deletedProperties: [id] });
const ids = (items: readonly WorkItem[]): string[] => items.map(({ card }) => card.id);

describe('the lenses', () => {
  it.each<[string, Record<string, PropertyValue>, Partial<Container>, string[]]>([
    ['mine by one person', { owner: 'me' }, {}, ['assigned']],
    ['mine among several', { team: ['you', 'me'] }, {}, ['assigned']],
    ['done, and mine', { owner: 'me', status: 'done' }, {}, ['completed']],
    ['late, and another’s', { owner: 'you', due: due('2026-12-22') }, {}, ['due']],
    ['due in seven days', { owner: 'you', due: due('2026-12-30') }, {}, ['due']],
    ['due in eight days', { owner: 'you', due: due('2026-12-31') }, {}, []],
    ['late, but done', { owner: 'you', due: due('2026-12-22'), status: 'done' }, {}, ['completed']],
    ['nobody’s', { status: 'todo' }, {}, ['unassigned']],
    ['nobody’s, on a board of nobody', {}, { cardProperties: [STATUS] }, []],
    ['last, where none is done', { owner: 'you', status: 'done' }, { doneWhen: null }, []],
  ])('has a card that is %s', (_, properties, change, lenses) => {
    const one = item(properties, { on: board(change) });
    expect(WORK_LENSES.filter((lens) => inLens(one, lens, reader))).toEqual(lenses);
  });

  it('keeps the reader’s own that are done when asked, and leaves out templates', () => {
    expect(inLens(item({ owner: 'me', status: 'done' }), 'assigned', reader, true)).toBe(true);
    const fields = { isTemplate: true, properties: {} };
    const template = createCard({ fields } as unknown as Block);
    expect(workItems(workBoard(BOARD, true), [template], SEOUL)).toEqual([]);
  });

  it('counts what the lenses show, the late, and those due by the end of the week', () => {
    const days = ['2026-12-22', '2026-12-23', '2026-12-27', '2026-12-28'];
    const open = days.map((day) => item({ owner: 'me', due: due(day) }));
    const done = item({ owner: 'me', status: 'done', due: due('2026-12-23') });
    const lenses = { assigned: 4, due: 4, unassigned: 0, completed: 1 };
    const headline = { open: 4, overdue: 1, thisWeek: 2 };
    expect(tallyWork([...open, done], reader)).toEqual({ lenses, ...headline });
    // With those done shown beside them, the lens has one more, and no more is open.
    const all = tallyWork([...open, done], reader, true);
    expect(all).toEqual({ lenses: { ...lenses, assigned: 5 }, ...headline });
  });

  it('narrows to a board, and to every word of a search in any case', () => {
    const other = board({ id: 'x', title: 'Archive' });
    const all = [item({}, { title: 'Write PAPER' }), item({}, { title: 'Paper', on: other })];
    const [first, second] = ids(all);
    const found = (query: string, boardId?: string) => ids(filterWork(all, { query, boardId }));
    expect(found(' ')).toEqual([first, second]);
    expect(found('paper launch')).toEqual([first]);
    expect(found('PAPER', 'x')).toEqual([second]);
    expect(found('paper missing')).toEqual([]);
  });
});

describe('when a card is due', () => {
  const MOMENT = due(Date.parse('2026-12-22T16:00:00Z'));
  it.each<[string, PropertyValue | undefined, string, object, string]>([
    ['the day before', due('2026-12-22'), SEOUL, {}, 'overdue'],
    ['a range that ends today', due('2026-12-20', '2026-12-23'), SEOUL, {}, 'today'],
    ['the last day of the week', due('2026-12-27'), SEOUL, {}, 'week'],
    ['the next week', due('2026-12-28'), SEOUL, {}, 'later'],
    ['no day', undefined, SEOUL, {}, 'none'],
    ['a moment today in Seoul', MOMENT, SEOUL, {}, 'today'],
    ['that moment in Los Angeles', MOMENT, 'America/Los_Angeles', {}, 'overdue'],
    // The 22nd anywhere on Earth ends on the 23rd in Seoul.
    ['a day that ends elsewhere', due('2026-12-22'), SEOUL, { deadlineTzMode: 'aoe' }, 'today'],
  ])('tells %s', (_, value, zone, mode, window) => {
    const on = board({ cardProperties: [property('due', 'date', mode)] });
    expect(dueWindow(item(value ? { due: value } : {}, { on, zone }), reader)).toBe(window);
  });

  it('is not late once done, and has a week that ends as the reader’s does', () => {
    expect(dueWindow(item({ status: 'done', due: due('2026-12-01') }), reader)).toBe('past');
    const sunday = item({ due: due('2026-12-27') });
    expect(dueWindow(sunday, workReader('me', TODAY, 7))).toBe('later');
  });
});

describe('the list', () => {
  const other = board({
    id: 'x',
    title: 'Archive',
    cardProperties: [
      property('status', 'select', { options: [option('n', 'New'), option('done', 'DOING')] }),
    ],
    doneWhen: null,
  });
  const cards = [
    item({ status: 'todo', due: due('2026-12-28') }, { title: 'Card 10' }),
    item({ status: 'doing', due: due('2026-12-22') }, { title: 'Card 9' }),
    item({ status: 'done' }, { title: 'Card 2' }),
    item({ status: 'done' }, { title: 'Card 1', on: other }),
    item({}, { title: 'Card 3' }),
  ];
  const titles = (items: readonly WorkItem[]) => items.map(({ card }) => card.title.slice(5));

  it.each([
    ['due', ['9', '10', '1', '2', '3']],
    ['updated', ['3', '1', '2', '9', '10']],
    ['board', ['1', '2', '3', '9', '10']],
  ] as const)('is in the order of %s', (sorting, order) => {
    expect(titles(sortWork(cards, sorting, 'en'))).toEqual(order);
  });

  it.each([
    ['due', ['due:overdue 9', 'due:later 10', 'due:none 1 2 3']],
    ['board', ['board:x 1', 'board:b 9 10 2 3']],
    // One heading for a status two boards write alike; what is done is last.
    ['status', ['status:todo 10', 'status:doing 9 1', 'status: 3', 'done 2']],
  ] as const)('is in groups by %s, each under its heading', (grouping, groups) => {
    const entries = workEntries(sortWork(cards, 'due', 'en'), grouping, reader, 'en');
    const line = entries.map((one) =>
      one.kind === 'group' ? `|${one.key}` : titles([one.item])[0],
    );
    expect(line.join(' ').slice(1).split(' |')).toEqual(groups);
  });
});

describe('the quick actions', () => {
  const multi = board({ cardProperties: [{ ...STATUS, type: 'multiSelect' }] });
  const boxed = board({
    cardProperties: [property('ticked', 'checkbox')],
    doneWhen: { kind: 'checkbox', propertyId: 'ticked' },
  });
  it.each<[string, WorkItem, PropertyValue | undefined, object | undefined]>([
    ['done', item({ status: 'todo' }), undefined, set({ status: 'done' })],
    ['open, as it was', item({ status: 'done' }), 'doing', set({ status: 'doing' })],
    ['open, at the first', item({ status: 'done' }), undefined, set({ status: 'todo' })],
    ['ticked', item({}, { on: boxed }), undefined, set({ ticked: 'true' })],
    ['not ticked', item({ ticked: 'true' }, { on: boxed }), undefined, unset('ticked')],
    [
      'done too',
      item({ status: ['todo'] }, { on: multi }),
      undefined,
      set({ status: ['todo', 'done'] }),
    ],
    ['nothing without a rule', item({}, { on: board({ doneWhen: null }) }), undefined, undefined],
  ])('makes a card %s', (_, one, before, patch) => {
    expect(donePatch(one, before)).toEqual(patch);
  });

  it.each([
    ['today', undefined, { from: '2026-12-23' }],
    ['tomorrow', due('2026-12-01'), { from: '2026-12-24' }],
    // A range keeps its length, and a moment its time of day.
    ['inAWeek', due('2026-12-01', '2026-12-03'), { from: '2026-12-28', to: '2026-12-30' }],
    ['today', due(Date.UTC(2026, 11, 1, 3)), { from: Date.UTC(2026, 11, 23, 3) }],
    // The hour New York's clocks repeat, from half past one to half past one: an hour elsewhere.
    [
      'today',
      due(Date.UTC(2026, 10, 1, 5, 30), Date.UTC(2026, 10, 1, 6, 30)),
      { from: Date.UTC(2026, 11, 23, 6, 30), to: Date.UTC(2026, 11, 23, 7, 30) },
      'America/New_York',
    ],
  ] as const)('moves a card to %s', (preset, had, value, zone: string = SEOUL) => {
    const one = item(had ? { due: had } : {});
    expect(duePatch(one, preset, TODAY, zone)).toEqual(set({ due: value }));
    expect(duePatch(one, undefined, TODAY, SEOUL)).toEqual(unset('due'));
    const undated = item({}, { on: board({ cardProperties: [STATUS] }) });
    expect(duePatch(undated, preset, TODAY, SEOUL)).toBeUndefined();
  });

  const team = board({ cardProperties: [property('team', 'multiPerson')] });
  it.each<[string | undefined, WorkItem, object | undefined]>([
    ['claim', item({ team: ['me'] }), set({ owner: 'me' })],
    ['take', item({ owner: 'you' }), set({ owner: 'me' })],
    ['unassign', item({ owner: 'me' }), unset('owner')],
    ['claim', item({ team: ['you'] }, { on: team }), set({ team: ['you', 'me'] })],
    ['unassign', item({ team: ['me', 'you'] }, { on: team }), set({ team: ['you'] })],
    ['unassign', item({ team: ['me'] }, { on: team }), unset('team')],
    [undefined, item({}, { on: board({ cardProperties: [STATUS] }) }), undefined],
  ])('offers to %s by the first property of people', (claim, one, patch) => {
    expect(claimOf(one, 'me')).toBe(claim);
    expect(claimPatch(one, 'me')).toEqual(patch);
  });
});
