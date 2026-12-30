/**
 * The insights taken along: the parts of the Markdown report that name the
 * cards asking for attention (`insights-report.ts`), and the CSV file of the
 * counts and the cards (`insights-csv.ts`), whose every row has the same
 * columns and none of whose texts a spreadsheet would run.
 */
import { afterEach, describe, expect, it } from 'vitest';

import {
  assigneeLoadOf,
  attentionOf,
  throughputOf,
} from '$lib/features/board-insights/insights-attention.ts';
import { insightsCsv } from '$lib/features/board-insights/insights-csv.ts';
import {
  completionOf,
  distributionOf,
  type InsightsCard,
} from '$lib/features/board-insights/insights-math.ts';
import { LISTED_MAX, markdownReport } from '$lib/features/board-insights/insights-report.ts';
import { formatsOf } from '$lib/features/board-insights/insights-texts.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { CSV_BOM } from '$lib/logic/csv.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';

import { BOARD, card, DUE, HELPERS, NAMES, OWNER, START, STATUS } from './fixtures.ts';

const NOW = Date.UTC(2026, 11, 16, 3);
const CLOCK = { nowMs: NOW, timeZone: 'Asia/Seoul', weekStart: 1 as const };
const done = completionOf(BOARD);

/** The properties the insights are read by: the board's own where none is chosen. */
interface By {
  due?: PropertyTemplate;
  person?: PropertyTemplate;
  completed?: PropertyTemplate;
}

const CARDS: InsightsCard[] = [
  card('a', { status: 'done', owner: 'ada', due: { from: '2026-12-03' } }),
  { ...card('b', { status: 'doing', due: { from: '2026-12-13' } }), title: 'Fix a|b' },
  { ...card('c', { status: 'planned', owner: 'grace', due: { from: '2026-12-18' } }), title: '' },
].map((one) => ({ ...one, updatedAt: NOW }));

/** What both read of `cards`, by the properties chosen. */
function read(cards: InsightsCard[], { due, person, completed }: By = {}) {
  if (!done) throw new Error('the board says what is done');
  return {
    attention: attentionOf(cards, { due: due ?? DUE, person: person ?? OWNER, done }, NAMES, CLOCK),
    load: assigneeLoadOf(cards, person ?? OWNER, done, NAMES),
    throughput: throughputOf(cards, done, completed, CLOCK),
  };
}

const report = (cards: InsightsCard[], locale: string): string =>
  markdownReport(
    {
      board: 'Launch',
      scope: 'All',
      today: '2026-12-16',
      kpis: { total: cards.length },
      ...read(cards),
      status: distributionOf(cards, STATUS, NAMES),
    },
    formatsOf(locale),
  );

const csv = (cards: InsightsCard[], by: By = {}, scope = 'Current view filter'): string =>
  insightsCsv(
    {
      ...{ scope, cards, done, status: STATUS, names: NAMES, clock: CLOCK },
      ...{ due: by.due ?? DUE, person: by.person ?? OWNER },
      ...read(cards, by),
      distribution: distributionOf(cards, STATUS, NAMES),
    },
    formatsOf('en-US'),
  );
/** The lines of a file, its mark taken off. */
/** The lines of a file with no ages counted, less the two columns of them, there all the same. */
const linesOf = (text: string): string[] => {
  const [head, ...rows] = text.slice(CSV_BOM.length).split('\r\n');
  const ages = ',"Days since last edit","Days since created"';
  const cut = (line: string, end: string): string => {
    expect(line.endsWith(end)).toBe(true);
    return line.slice(0, line.length - end.length);
  };
  return [cut(head ?? '', ages), ...rows.map((row) => row && cut(row, ',,'))];
};

afterEach(() => {
  void setLocale('en', { reload: false });
});

describe('the report', () => {
  it('says how much is done, names the cards at risk, and who holds what', () => {
    const text = report(CARDS, 'en-US');
    const parts = text.slice(text.indexOf('## Throughput'), text.indexOf('## Distribution'));
    expect(parts).toBe(
      [
        '## Throughput',
        '',
        '- Completion rate: 33.3% (1 of 3)',
        '- Done cards changed in the last 7 days: 1 (By the last change of each card, not a completion date)',
        '- Done cards changed in the last 30 days: 1 (By the last change of each card, not a completion date)',
        '',
        '## Needs attention',
        '',
        'Open cards that need attention: 2 of 2',
        '',
        '- Overdue: 1',
        '- Due within 3 days: 1',
        '- Open and unassigned: 1',
        '',
        '### Overdue',
        '',
        '| Card | Due | Owner |',
        '| --- | --- | --- |',
        '| Fix a\\|b | Dec 13, 2026 (3 days ago) |  |',
        '',
        '### Due within 3 days',
        '',
        '| Card | Due | Owner |',
        '| --- | --- | --- |',
        '| Untitled | Dec 18, 2026 (in 2 days) | Grace |',
        '',
        '### Open and unassigned',
        '',
        '| Card | Due | Owner |',
        '| --- | --- | --- |',
        '| Fix a\\|b | Dec 13, 2026 (3 days ago) |  |',
        '',
        '## Open and done cards: Owner',
        '',
        '| Owner | Open | Done |',
        '| --- | ---: | ---: |',
        '| Grace | 1 | 0 |',
        '| Ada | 0 | 1 |',
        '| Unassigned | 1 | 0 |',
        '',
        '',
      ].join('\n'),
    );
    expect(text).toContain('## Distribution: Status');
  });

  it('is said in Korean to a Korean reader', () => {
    void setLocale('ko', { reload: false });
    const text = report(CARDS, 'ko-KR');
    expect(text).toContain('## 살펴볼 카드');
    expect(text).toContain('완료되지 않은 카드 2개 중 2개를 살펴봐야 합니다.');
    expect(text).toContain('| Fix a\\|b | 2026. 12. 13. (3일 전) |  |');
    expect(text).toContain('- 3일 안에 마감: 1');
  });

  it('names the first cards of a long group and counts the others', () => {
    const many = Array.from({ length: LISTED_MAX + 5 }, (_, at) =>
      card(`late ${String(at)}`, { status: 'doing', owner: 'ada', due: { from: '2026-12-01' } }),
    );
    const text = report(many, 'en-US');
    expect(text.match(/^\| late \d+ \|/gm)).toHaveLength(LISTED_MAX);
    expect(text).toContain('Not listed here: 5 more');
  });
});

describe('the CSV file', () => {
  it('holds the counts, then a row for each card, all of the same columns', () => {
    const text = csv(CARDS);
    expect(text.startsWith(CSV_BOM)).toBe(true);
    expect(linesOf(text)).toEqual([
      '"Section","Name","Cards","Done","Status","Assignee (Owner)","Due date (Due)","Days left (Due)","Needs attention"',
      '"Summary","Cards counted: Current view filter",3,1,,,,,',
      '"Summary","Done cards changed in the last 7 days (By the last change of each card, not a completion date)",1,1,,,,,',
      '"Summary","Done cards changed in the last 30 days (By the last change of each card, not a completion date)",1,1,,,,,',
      '"Status","Planned",1,0,,,,,',
      '"Status","In progress",1,0,,,,,',
      '"Status","In review",0,0,,,,,',
      '"Status","Blocked",0,0,,,,,',
      '"Status","Done",1,1,,,,,',
      '"Open and done cards (Owner)","Grace",1,0,,,,,',
      '"Open and done cards (Owner)","Ada",1,1,,,,,',
      '"Open and done cards (Owner)","Unassigned",1,0,,,,,',
      '"Needs attention","Overdue",1,0,,,,,',
      '"Needs attention","Due within 3 days",1,0,,,,,',
      '"Needs attention","Open and unassigned",1,0,,,,,',
      '"Card","a",1,1,"Done","Ada","2026-12-03",-13,',
      '"Card","Fix a|b",1,0,"In progress",,"2026-12-13",-3,"Overdue, Open and unassigned"',
      '"Card",,1,0,"Planned","Grace","2026-12-18",2,"Due within 3 days"',
      '',
    ]);
  });

  it('names the cards, the date and the people it was read by', () => {
    const completed: PropertyTemplate = { ...DUE, id: 'on', name: 'Completed on' };
    const cards = [
      card('a', { status: 'done', on: { from: '2026-12-15' }, helpers: ['grace'] }),
      card('b', { status: 'done', start: { from: '2026-12-14' }, owner: 'ada' }),
      card('c', { status: 'doing', start: { from: '2026-12-14' }, helpers: ['linus'] }),
    ];
    const [head, ...rows] = linesOf(
      csv(cards, { due: START, person: HELPERS, completed }, 'All board cards'),
    );
    expect(head).toBe(
      '"Section","Name","Cards","Done","Status","Assignee (Helpers)","Due date (Start)","Days left (Start)","Needs attention"',
    );
    expect(rows.slice(0, 4)).toEqual([
      '"Summary","Cards counted: All board cards",3,2,,,,,',
      '"Summary","Completed in the last 7 days (By “Completed on”)",1,1,,,,,',
      '"Summary","Completed in the last 30 days (By “Completed on”)",1,1,,,,,',
      '"Summary","Done cards with no “Completed on” date",1,1,,,,,',
    ]);
    expect(rows).toContain('"Open and done cards (Helpers)","Grace",1,1,,,,,');
    expect(rows).toContain('"Card","c",1,0,"In progress","Linus","2026-12-14",-2,"Overdue"');
  });

  it('quotes what a text holds, and never lets one run as a formula', () => {
    const titles = ['=HYPERLINK("http://x")', '+1+1', '@SUM(A1)', '-2+3', 'two\nlines, "quoted"'];
    const text = csv(titles.map((title, at) => ({ ...card(String(at)), title })));
    expect(text).toContain('"\'=HYPERLINK(""http://x"")"');
    expect(text).toContain('"\'+1+1"');
    expect(text).toContain('"\'@SUM(A1)"');
    expect(text).toContain('"\'-2+3"');
    expect(text).toContain('"two\nlines, ""quoted"""');
  });

  it('leaves the cells of what the board does not have empty', () => {
    const text = insightsCsv(
      {
        ...{ scope: 'All board cards', cards: [card('a')], done: undefined },
        ...{ status: undefined, due: undefined },
        ...{ person: undefined, names: NAMES, clock: CLOCK, throughput: undefined },
        ...{ attention: undefined, load: undefined, distribution: undefined },
      },
      formatsOf('en-US'),
    );
    expect(linesOf(text)).toEqual([
      '"Section","Name","Cards","Done","Status","Assignee","Due date","Days left","Needs attention"',
      '"Summary","Cards counted: All board cards",1,,,,,,',
      '"Card","a",1,,,,,,',
      '',
    ]);
  });
});
