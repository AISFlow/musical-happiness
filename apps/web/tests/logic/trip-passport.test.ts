/** A trip's passport: what it may tell, its notes as lines, and the file it is written as. */
import { describe, expect, it } from 'vitest';

import {
  bodyFiles,
  linkLimits,
  noteLines,
  passportHtml,
  passportName,
  withinLimits,
} from '../../src/lib/logic/trip-passport.ts';
import type { SharedTripSnapshot, TripNote } from '../../src/lib/logic/trip-wire.ts';

import { expense, notePlace } from './support/trip-fixtures.ts';

type Node = Record<string, unknown>;
const text = (words: string, href?: string): Node => ({
  type: 'text',
  text: words,
  ...(href ? { marks: [{ type: 'link', attrs: { href } }] } : {}),
});
const node = (type: string, content: Node[] = [], attrs: Node = {}): Node => ({
  type,
  attrs,
  content,
});
const p = (...content: Node[]): Node => node('paragraph', content);

describe('what a passport may tell', () => {
  const settings = {
    budgetHomeMinor: 5,
    exchangeRates: { USD: 2 },
    shareHideExpenses: false,
    shareHideSensitiveNotes: false,
  };
  const body = node('doc', [p(text('Hello')), node('file', [], { fileId: 'f1' })]);
  const trip = {
    settings,
    settlement: { totalHomeMinor: 7 },
    expenses: [
      expense({ id: 'e', amountMinor: 1, currency: 'KRW', notes: 'PIN', fileIds: ['f2'] }),
    ],
    notes: [
      { id: 'o', sectionKind: 'overview', body },
      { id: 'd', sectionKind: 'day', body },
    ] as unknown as TripNote[],
    extractedPlaces: [notePlace('o', 1, { sectionKind: 'overview' }), notePlace('d', 1)],
  } as unknown as SharedTripSnapshot;

  it.each([
    ['all of a link that hides nothing', {}, true, true],
    ['no money of one that hides its expenses', { shareHideExpenses: true }, false, true],
    ['no private notes of one that hides them', { shareHideSensitiveNotes: true }, true, false],
  ])('is %s', (_what, hides, money, privateNotes) => {
    const limits = linkLimits({ ...trip, settings: { ...trip.settings, ...hides } });
    expect(limits).toEqual({ money, privateNotes });
    const told = withinLimits(trip, limits);
    expect(told.settlement).toEqual(money ? trip.settlement : null);
    expect(told.settings.budgetHomeMinor).toBe(money ? 5 : null);
    expect(told.expenses.map((one) => [one.notes, one.fileIds])).toEqual(
      money ? [privateNotes ? ['PIN', ['f2']] : ['', []]] : [],
    );
    expect(told.notes.map((one) => [one.id, bodyFiles(one.body)])).toEqual(
      privateNotes
        ? [
            ['o', ['f1']],
            ['d', ['f1']],
          ]
        : [['d', []]],
    );
    expect(told.extractedPlaces.map((one) => one.noteId)).toEqual(
      privateNotes ? ['o', 'd'] : ['d'],
    );
  });

  it('has no money where the link’s answer has none, whatever its settings say', () => {
    const without = { ...trip, settlement: null };
    expect(linkLimits(without).money).toBe(false);
    expect(withinLimits(without, { money: true, privateNotes: true }).expenses).toEqual([]);
  });
});

describe('a note as lines', () => {
  const nameOf = (id: string): string | undefined => (id === 'u1' ? 'Ari' : undefined);
  const lines = (content: Node[], places = [notePlace('d', 1, { label: 'Pier' })]): string[] =>
    noteLines(node('doc', content), nameOf, places).map(
      (line) => `${String(line.depth)}${line.mark} ${line.text}`,
    );

  it('keeps lists, tasks, tables and who is named, and leaves out one it cannot name', () => {
    const mention = (userId: string): Node => node('mention', [], { userId });
    expect(
      lines([
        node('heading', [text('Plan')]),
        node('taskList', [
          node('taskItem', [p(text('Tickets'))], { checked: true }),
          node('taskItem', [
            p(text('Pack')),
            node('bulletList', [node('listItem', [p(text('Hat'))])]),
          ]),
        ]),
        node('orderedList', [node('listItem', [p(text('Bus')), p(text('Row 3'))])], { start: 4 }),
        node('table', [
          node('tableRow', [node('tableCell', [p(text('A'))]), node('tableCell', [p(text('B'))])]),
        ]),
        p(text('With '), mention('u1'), mention('u2')),
        p(text('Booking', 'https://stay.example/7'), text(' '), text('x', 'javascript:alert(1)')),
      ]),
    ).toEqual([
      '0 Plan',
      '1☑ Tickets',
      '1☐ Pack',
      '2• Hat',
      '14. Bus',
      '1 Row 3',
      '0 A | B',
      '0 With @Ari',
      '0 Booking (https://stay.example/7) x',
    ]);
  });

  it.each([
    ['09:00 Pier 1.0, 2.0', []],
    ['Pier — https://www.google.com/maps/@1,2,15z', []],
    ['Pier https://www.google.com/maps/@1,2,15z bring cash', ['bring cash']],
    ['09:00 Pier 1.0, 2.0 https://menu.example', ['menu.example']],
    [`Pier 1.0, 2.0 a${' '.repeat(80_000)}b`, ['a ', ' b']],
  ])('leaves out a line only where the schedule says all of it: %.40s', (line, kept) => {
    const from = performance.now();
    const left = lines([p(text(line))]);
    expect(performance.now() - from).toBeLessThan(1_000);
    expect(left).toHaveLength(Math.min(kept.length, 1));
    for (const words of kept) expect(left[0]).toContain(words);
  });

  const stay = 'https://stay.example/7';
  const bold = (words: string, href: string): Node => {
    const { marks, ...rest } = text(words, href);
    return { ...rest, marks: [{ type: 'bold' }, ...(marks as Node[])] };
  };
  it.each([
    ['a link partly bold', p(bold('Boo', stay), text('king', stay)), `Booking (${stay})`],
    [
      'a mail link',
      p(text('Help', 'mailto:help@example.com?subject=x')),
      'Help (help@example.com)',
    ],
    [
      'one that says so',
      p(text('help@example.com', 'mailto:help@example.com')),
      'help@example.com',
    ],
    ['a mail link of none', p(text('Help', 'mailto:javascript:x')), 'Help'],
    ['a bookmark', node('bookmarkCard', [], { title: 'Inn', url: stay }), `Inn (${stay})`],
    ['one without an address', node('bookmarkCard', [], { title: 'Inn', url: ' ' }), 'Inn'],
  ])('writes where %s goes, once', (_what, line, told) => {
    expect(lines([line])).toEqual([`0 ${told}`]);
  });
});

describe('the file', () => {
  const hostile = `"><script>alert('x')</script>&`;
  const html = passportHtml({
    language: 'en',
    title: hostile,
    facts: [[hostile, hostile]],
    sections: [
      {
        level: 2,
        heading: hostile,
        aside: hostile,
        parts: [
          { kind: 'text', text: hostile },
          { kind: 'table', heads: [hostile], rows: [[hostile]] },
          { kind: 'lines', lines: [{ kind: 'text', mark: hostile, text: hostile, depth: 9 }] },
          {
            kind: 'stops',
            stops: ['https://maps.example/?a="><b>', 'javascript:alert(1)', 'data:text/html,x'].map(
              (url) => ({
                number: 1,
                time: hostile,
                name: hostile,
                where: hostile,
                url,
                leg: hostile,
              }),
            ),
          },
        ],
      },
    ],
  });
  const page = html.replace(/<style>[\s\S]*<\/style>/, '');

  it('refuses every request, script and form by its own policy', () => {
    expect(html).toContain(
      `content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"`,
    );
    expect(html).not.toMatch(/url\(|@import|src=/);
  });

  it('has what people wrote as text, and only links of the web', () => {
    // Every element there is: those of the writer, and none that came in with a text.
    expect([...new Set(page.match(/<[a-z!][^\s>]*/gi))].map((tag) => tag.slice(1)).sort()).toEqual(
      '!doctype a body dd div dl dt h1 h2 head html li meta ol p small span strong table tbody td th thead title tr'.split(
        ' ',
      ),
    );
    expect(page.match(/href="[^"]*"/g)).toEqual(['href="https://maps.example/?a=%22%3E%3Cb%3E"']);
    expect(page.match(/&lt;script&gt;/g)?.length).toBeGreaterThan(20);
  });
});

it.each([
  ['Jeju: Spring / 2031!', 'jeju-spring-2031-passport'],
  ['제주 봄 여행', '제주-봄-여행-passport'],
  ['✈️', 'trip-passport'],
])('is named after its trip: %s', (title, name) => {
  expect(passportName(title)).toBe(name);
});
