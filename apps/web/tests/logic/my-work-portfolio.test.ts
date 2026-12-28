/**
 * The reader's work as a whole: the two weeks ahead of it by day, what one action writes to
 * cards of several boards, and the list as a file for a spreadsheet and for a calendar.
 */
import { describe, expect, it } from 'vitest';

import { csvText } from '$lib/logic/csv.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { eachInTurn, planBatch, type BatchAction } from '$lib/logic/my-work-batch.ts';
import { datedWork, workCalendar, workRows } from '$lib/logic/my-work-export.ts';
import { horizonKeyOf, horizonOf } from '$lib/logic/my-work-horizon.ts';
import { workBoard, workItems, workReader, type WorkItem } from '$lib/logic/my-work.ts';
import {
  createCard,
  type Block,
  type Container,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';

const SEOUL = 'Asia/Seoul';
/** Wednesday. */
const TODAY = '2026-12-23' as CalendarDate;
const reader = workReader('me', TODAY, 1);
const day = (date: string) => date as CalendarDate;
const property = (id: string, type: string, more: object = {}) =>
  ({ id, name: id, type, options: [], ...more }) as PropertyTemplate;
const DUE = property('due', 'date');
const OWNER = property('owner', 'person');
const STATUS = property('status', 'select', {
  options: ['doing', 'done'].map((id) => ({ id, label: id, color: 'blue' })),
});
const BOARD = {
  id: 'b',
  title: 'Launch',
  dueDatePropertyId: 'due',
  doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
  cardProperties: [STATUS, DUE, OWNER],
} as unknown as Container;

interface On {
  board?: Partial<Container>;
  canEdit?: boolean;
  zone?: string;
}
function item(
  id: string,
  properties: Record<string, PropertyValue> = {},
  { board = {}, canEdit = true, zone = SEOUL }: On = {},
): WorkItem {
  const block = { id, title: id, type: 'card', updatedAt: Date.UTC(2026, 11, 20, 3) };
  const card = createCard({ ...block, fields: { properties } } as unknown as Block);
  const [one] = workItems(workBoard({ ...BOARD, ...board }, canEdit), [card], zone);
  if (!one) throw new Error('the card is a template');
  return one;
}
const due = (from: string | number, to?: string): PropertyValue => ({ from, ...(to && { to }) });

describe('the two weeks ahead', () => {
  const EVENING = due(Date.parse('2026-12-23T16:00:00Z'));
  it.each<[string, WorkItem, string | undefined]>([
    ['late', item('a', { due: due('2026-12-01') }), 'overdue'],
    ['late once, but done', item('a', { due: due('2026-12-01'), status: 'done' }), undefined],
    ['the last day of a range', item('a', { due: due('2026-12-20', '2026-12-25') }), '2026-12-25'],
    ['tomorrow already in Seoul', item('a', { due: EVENING }), '2026-12-24'],
    ['today in Lisbon', item('a', { due: EVENING }, { zone: 'Europe/Lisbon' }), '2026-12-23'],
    ['no day', item('a'), undefined],
  ])('counts a card by %s', (_, one, key) => {
    expect(horizonKeyOf(one, reader)).toBe(key);
  });

  it('has what is late and fourteen days, their bars beside the busiest day', () => {
    const on = (date: string, count: number) =>
      Array.from({ length: count }, (_, at) => item(`${date}-${at}`, { due: due(date) }));
    const quiet = [...on('2026-12-23', 1), ...on('2027-01-05', 2), ...on('2027-01-06', 3)];
    const buckets = horizonOf(quiet, reader);
    expect([buckets.length, buckets[1]?.key, buckets.at(-1)?.key]).toEqual([
      15,
      '2026-12-23',
      '2027-01-05',
    ]);
    // The sixth of January is the fifteenth day: on no bar, and no measure of the others.
    const counted = (all: typeof buckets) =>
      all.filter(({ count }) => count > 0).map(({ count, share }) => [count, share]);
    expect(counted(buckets)).toEqual([
      [1, 0.2],
      [2, 0.4],
    ]);
    const busy = [...on('2026-12-01', 30), ...on('2026-12-24', 10), ...on('2026-12-25', 5)];
    expect(counted(horizonOf(busy, reader))).toEqual([
      [30, 1],
      [10, 1],
      [5, 0.5],
    ]);
  });
});

describe('an action on several cards', () => {
  const cards = [
    item('mine', { owner: 'me', due: due('2026-12-20', '2026-12-22'), status: 'doing' }),
    item('theirs', { owner: 'you', due: due('2026-12-28') }),
    item('done', { status: 'done' }),
    item('bare', {}, { board: { cardProperties: [], doneWhen: null } }),
    item('fixed', { owner: 'me' }, { canEdit: false }),
  ];
  const set = (id: string, value: PropertyValue) => ({ updatedProperties: { [id]: value } });
  const unset = (id: string) => ({ deletedProperties: [id] });
  const monday = { from: '2026-12-28' };

  it.each<[string, BatchAction, Record<string, object>, string[]]>([
    [
      'due on a day, a range keeping its length',
      { kind: 'due', day: day('2026-12-28') },
      { mine: set('due', { from: '2026-12-26', to: '2026-12-28' }), done: set('due', monday) },
      ['theirs'],
    ],
    [
      'due on none',
      { kind: 'due', day: undefined },
      { mine: unset('due'), theirs: unset('due') },
      ['done'],
    ],
    [
      'done, and none open again',
      { kind: 'done' },
      { mine: set('status', 'done'), theirs: set('status', 'done') },
      ['done'],
    ],
    [
      'the reader’s, and none given back',
      { kind: 'claim' },
      { theirs: set('owner', 'me'), done: set('owner', 'me') },
      ['mine'],
    ],
    [
      'not the reader’s, and none taken',
      { kind: 'unassign' },
      { mine: { updatedProperties: {}, ...unset('owner') } },
      ['theirs', 'done'],
    ],
  ])('makes them %s', (_, action, patches, settled) => {
    const plan = planBatch(cards, action, { me: 'me', timeZone: SEOUL });
    const written = plan.changes.map(({ item: { card }, patch }) => [card.id, patch]);
    expect(Object.fromEntries(written)).toEqual(patches);
    // A board that is read-only or has no such property is told of, and written nothing.
    expect([plan.settled, plan.skipped]).toEqual([settled, ['bare', 'fixed']]);
  });

  it('takes the reader off every property that has them, and gives them no second one', () => {
    const types = ['multiPerson', 'multiPerson', 'person'];
    const board = { cardProperties: [OWNER, ...types.map((type, at) => property(`p${at}`, type))] };
    const held = { owner: 'you', p0: ['you', 'me', 'them'], p1: ['me'], p2: 'me' };
    const cards = [item('mine', held, { board }), item('theirs', { p0: ['them'] }, { board })];
    const plan = planBatch(cards, { kind: 'unassign' }, { me: 'me', timeZone: SEOUL });
    expect(plan.changes.map(({ patch }) => patch)).toEqual([
      { updatedProperties: { p0: ['you', 'them'] }, deletedProperties: ['p1', 'p2'] },
    ]);
    expect([plan.settled, plan.skipped]).toEqual([['theirs'], []]);
    const claimed = planBatch(cards, { kind: 'claim' }, { me: 'me', timeZone: SEOUL });
    expect(claimed.changes.map(({ item: { card } }) => card.id)).toEqual(['theirs']);
    expect(claimed.settled).toEqual(['mine']);
  });

  it('runs in their order, no more at a time than asked', async () => {
    const begun: number[] = [];
    const answers: (() => void)[] = [];
    const work = (one: number) => {
      begun.push(one);
      return new Promise<void>((resolve) => answers.push(resolve));
    };
    const all = eachInTurn([1, 2, 3, 4, 5], 2, work);
    expect(begun).toEqual([1, 2]);
    for (let at = 0; at < 5; at += 1) {
      answers[at]?.();
      await Promise.resolve();
      expect(begun.length).toBe(Math.min(5, at + 3));
    }
    await all;
    expect(begun).toEqual([1, 2, 3, 4, 5]);
  });
});

describe('the list as a file', () => {
  const words = {
    boardOf: ({ on }: WorkItem) => on.board.title,
    cardOf: ({ card }: WorkItem) => card.title,
  };

  it('is a row a card for a spreadsheet, which runs no text of it', () => {
    const headings = ['Board', 'Card', 'Status', 'Due date', 'Bucket', 'Assignees', 'Updated'];
    const nameOf = (id: string) => ({ me: 'Kim, "K"' })[id] ?? `+${id}`;
    const rows = [
      item('=1+1', { due: due('2026-12-22'), owner: 'me', status: 'doing' }),
      item('  @sum', { owner: 'you' }, { board: { title: '한글' } }),
    ];
    const file = workRows(rows, reader, { ...words, headings, nameOf, bucketOf: (one) => one });
    expect(csvText(file).split('\r\n')).toEqual([
      `\uFEFF${headings.map((one) => `"${one}"`).join(',')}`,
      `"Launch","'=1+1","doing","2026-12-22","overdue","Kim, ""K""","2026-12-20T03:00:00Z"`,
      `"한글","'  @sum",,,"none","'+you","2026-12-20T03:00:00Z"`,
      '',
    ]);
  });

  it('is an event a dated card for a calendar, each with its own words', () => {
    const forged = 'END:VEVENT\r\nX-EVIL:1';
    const at = Date.parse('2026-12-25T05:30:00Z');
    const rows = [
      item('undated'),
      item(forged, { due: due('2026-12-22', '2026-12-24') }),
      item('END:VEVENT', { due: due(at) }),
    ];
    expect(datedWork(rows).map(({ card }) => card.id)).toEqual([forged, 'END:VEVENT']);
    const about = ({ card }: WorkItem) => `Status; ${card.id}`;
    const hrefOf = () => 'https://fvoci.test/c';
    const lines = workCalendar(rows, { ...words, name: 'Work', about, hrefOf }, at).split('\r\n');
    const event = (uid: string, text: string, ...when: string[]) => [
      'BEGIN:VEVENT',
      `UID:${uid}@fvoci`,
      'DTSTAMP:20261225T053000Z',
      ...when,
      `SUMMARY:[Launch] ${text}`,
      'URL:https://fvoci.test/c',
      `DESCRIPTION:Status\\; ${text}`,
      'END:VEVENT',
    ];
    const escaped = 'END:VEVENT\\nX-EVIL:1';
    const [from, to] = ['DTSTART;VALUE=DATE:20261222', 'DTEND;VALUE=DATE:20261225'];
    expect(lines.slice(lines.indexOf('BEGIN:VEVENT'))).toEqual([
      ...event(escaped, escaped, from, to),
      ...event('END:VEVENT', 'END:VEVENT', 'DTSTART:20261225T053000Z'),
      'END:VCALENDAR',
      '',
    ]);
  });
});
