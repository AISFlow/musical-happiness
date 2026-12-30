/**
 * How long the open cards have waited (`insights-aging.ts`): whole days passed,
 * the same in every time zone, in five bands without a gap; their median and
 * 85th percentile; the group that stands still the longest; and the same said
 * in the Markdown report and the CSV file.
 */
import { describe, expect, it } from 'vitest';

import {
  AGE_BANDS,
  agingOf,
  bandOf,
  daysSince,
  type Aging,
} from '$lib/features/board-insights/insights-aging.ts';
import { insightsCsv } from '$lib/features/board-insights/insights-csv.ts';
import {
  completionOf,
  distributionOf,
  type InsightsCard,
} from '$lib/features/board-insights/insights-math.ts';
import { markdownReport } from '$lib/features/board-insights/insights-report.ts';
import { formatsOf } from '$lib/features/board-insights/insights-texts.ts';
import { CSV_BOM } from '$lib/logic/csv.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';

import { BOARD, card, NAMES, STATUS, TAGS } from './fixtures.ts';

const DAY = 86_400_000;
const NOW = Date.UTC(2026, 11, 16, 3);
const CLOCK = { nowMs: NOW, timeZone: 'Asia/Seoul', weekStart: 1 as const };
const done = completionOf(BOARD);

/** A card of `status`, last edited and made so many days ago. */
const aged = (id: string, status: string, edited: number, created = edited): InsightsCard => ({
  ...card(id, status === '' ? {} : { status }),
  updatedAt: NOW - edited * DAY,
  createdAt: NOW - created * DAY,
});

/** Two groups that wait; one that is done, untouched for longer than any. */
const CARDS = [
  aged('new', 'planned', 0, 40),
  aged('p2', 'planned', 2, 2),
  aged('r|1', 'review', 20, 35),
  aged('r2', 'review', 15),
  aged('r3', 'review', 8),
  aged('old', 'done', 90),
];

const read = (cards: InsightsCard[], property: PropertyTemplate = STATUS): Aging => {
  const aging = agingOf(cards, {
    nowMs: NOW,
    done,
    distribution: distributionOf(cards, property, NAMES),
  });
  if (!aging) throw new Error('no open card');
  return aging;
};
const held = ({ bands }: Aging['edited']): string[][] => bands.map((band) => band.cardIds);

describe('the days a card has waited', () => {
  it('are whole ones passed, and none where a clock ahead wrote the time', () => {
    expect(daysSince(NOW - 3 * DAY, NOW)).toBe(3);
    expect(daysSince(NOW - 3 * DAY + 1, NOW)).toBe(2);
    expect(daysSince(NOW + DAY, NOW)).toBe(0);
  });

  it('fall in bands that meet with no day between them or in two', () => {
    const edges = [0, 2, 3, 7, 8, 14, 15, 30, 31, 4000].map(bandOf);
    expect(edges).toEqual(AGE_BANDS.flatMap(({ id }) => [id, id]));
  });
});

describe('the aging of the open cards', () => {
  it('spreads them over the bands by either measure, the longest waiting first', () => {
    const aging = read([...CARDS, aged('r4', 'review', 12)]);
    expect(held(aging.edited)).toEqual([['p2', 'new'], [], ['r4', 'r3'], ['r|1', 'r2'], []]);
    expect(held(aging.created)).toEqual([['p2'], [], ['r4', 'r3'], ['r2'], ['new', 'r|1']]);
    expect(aging.doneLeftOut).toBe(1);
  });

  it('has its median and 85th percentile to a tenth of a day', () => {
    // 0, 2, 8, 15, 20: the 85th percentile is 0.4 of the way from 15 to 20.
    expect(read(CARDS).edited).toMatchObject({ p50: 8, p85: 17 });
    expect(read([aged('a', '', 1), aged('b', '', 2)]).edited).toMatchObject({ p50: 1.5, p85: 1.9 });
  });

  it('names the open group longest without an edit the bottleneck, never the done', () => {
    const { groups, bottleneck } = read(CARDS);
    expect(groups.map(({ key, count, median, stale }) => [key, count, median, stale])).toEqual([
      ['review', 3, 15, ['r|1', 'r2']],
      ['planned', 2, 1, []],
    ]);
    expect(bottleneck?.key).toBe('review');
  });

  it('puts the group with more stale cards first of two that wait as long', () => {
    const tied = [
      ...[aged('a', 'planned', 10), aged('b', 'planned', 10)],
      ...[aged('c', 'doing', 0), aged('d', 'doing', 20)],
    ];
    expect(read(tied).groups.map((group) => group.key)).toEqual(['doing', 'planned']);
  });

  it('has no bottleneck where every group moved today, and is none where no card is open', () => {
    expect(read([aged('a', 'planned', 0)]).bottleneck).toBeUndefined();
    expect(agingOf([aged('a', 'done', 9)], { nowMs: NOW, done, distribution: undefined })).toBe(
      undefined,
    );
    const ungrouped = agingOf(CARDS, { nowMs: NOW, done: undefined, distribution: undefined });
    expect(ungrouped).toMatchObject({ groups: [], bottleneck: undefined, doneLeftOut: 0 });
  });

  it('counts a card in each group it is of, and one with no value in its own', () => {
    const tagged = { ...card('t', { tags: ['ui', 'api'] }), updatedAt: NOW - 4 * DAY };
    const { groups } = read([tagged, aged('n', '', 6)], TAGS);
    expect(groups.map(({ label, median }) => [label, median])).toEqual([
      ['No value', 6],
      ['UI', 4],
      ['API', 4],
    ]);
  });
});

describe('the aging taken along', () => {
  const format = formatsOf('en-US');

  it('is a section of the report, its groups as text', () => {
    const text = markdownReport(
      {
        ...{ board: 'Launch', scope: 'All', today: '2026-12-16', kpis: { total: 6 } },
        aging: read(CARDS),
      },
      format,
    );
    expect(text.slice(text.indexOf('## Card aging'))).toBe(
      [
        '## Card aging',
        '',
        'Open cards only, in whole days. A comment is not counted as an edit.',
        '',
        '- Since last edit: median 8 days, 85th percentile 17 days',
        '- Since created: median 15 days, 85th percentile 37 days',
        '- Bottleneck by Status: In review (median 15 days since last edit, cards: 3, over 14 days: 2)',
        '',
        '| Card aging | Since last edit | Since created |',
        '| --- | ---: | ---: |',
        '| Under 3 days | 2 | 1 |',
        '| 3–7 days | 0 | 0 |',
        '| 8–14 days | 1 | 1 |',
        '| 15–30 days | 2 | 1 |',
        '| Over 30 days | 0 | 2 |',
        '',
        '### By Status, longest since last edit first',
        '',
        '| Status | Cards | Median since last edit | Over 14 days |',
        '| --- | ---: | ---: | ---: |',
        '| In review | 3 | 15 days | 2 |',
        '| Planned | 2 | 1 day | 0 |',
        '',
        'Done cards left out: 1',
        '',
      ].join('\n'),
    );
  });

  it('takes no name of a property or an option for markup', () => {
    const [first, ...others] = STATUS.options;
    const options = [{ ...first, id: 'planned', label: '*a*|@ada' }, ...others];
    const aging = read(CARDS, { ...STATUS, name: 'Sta|tus @ops', options } as PropertyTemplate);
    const input = { board: 'B', scope: 'All', today: '2026-12-16', kpis: { total: 6 }, aging };
    const text = markdownReport(input, format);
    expect(text).toContain('| Sta\\|tus @\u200bops | Cards |');
    expect(text).toContain('| \\*a\\*\\|@\u200bada | 2 |');
    expect(text).not.toMatch(/@(?!\u200b)/);
  });

  it('is rows of the CSV file, and two columns more on every row', () => {
    const text = insightsCsv(
      {
        ...{ scope: 'All', cards: CARDS, done, status: STATUS, due: undefined, person: undefined },
        ...{ names: NAMES, clock: CLOCK, throughput: undefined, attention: undefined },
        ...{ load: undefined, distribution: undefined, aging: read(CARDS) },
      },
      format,
    );
    const lines = text.slice(CSV_BOM.length).split('\r\n').slice(0, -1);
    expect(lines[0]).toMatch(/"Needs attention","Days since last edit","Days since created"$/);
    expect(lines).toContain('"Summary","Card aging (Median)",5,,,,,,,8,15');
    expect(lines).toContain('"Card aging (Since last edit)","Under 3 days",2,,,,,,,,');
    expect(lines).toContain('"Median since last edit (Status)","In review",3,,,,,,,15,');
    expect(lines).toContain('"Over 14 days (Status)","In review",2,,,,,,,,');
    expect(lines).toContain('"Card","new",1,0,"Planned",,,,,0,40');
    // A done card has waited for nothing.
    expect(lines).toContain('"Card","old",1,1,"Done",,,,,,');
    expect(new Set(lines.map((line) => line.split(',').length))).toEqual(new Set([11]));
  });
});
