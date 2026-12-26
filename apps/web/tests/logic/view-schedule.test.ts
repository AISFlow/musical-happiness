/**
 * The dated cards of the days in view as a Markdown list (logic/view-schedule.ts),
 * and which days of a chart are in sight. Days are calendar dates: the same in
 * whichever zone the tests run.
 */
import { describe, expect, it } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import type { Axis } from '$lib/logic/gantt.ts';
import {
  daysInSight,
  scheduleMarkdown,
  spansWithin,
  type Schedule,
} from '$lib/logic/view-schedule.ts';

const day = (text: string): CalendarDate => text as CalendarDate;
const days = (first: string, last = first) => ({ first: day(first), last: day(last) });

const schedule = (over: Partial<Schedule> = {}): Schedule => ({
  subject: ['Plan', 'Month'],
  window: days('2026-12-01', '2026-12-31'),
  items: [],
  locale: 'en',
  today: day('2026-12-16'),
  words: { none: 'No dated cards.', at: (on, time) => `${on}, ${time}` },
  ...over,
});
/** The blanks `Intl` puts between the parts of a range are not the plain one. */
const plain = (text: string): string => text.replace(/[^\S\n]/g, ' ');

describe('the list of a schedule', () => {
  it('names the board, the view and the days, then each card after its day', () => {
    const items = [
      { ...days('2026-12-04', '2026-12-10'), title: 'Design', time: undefined },
      { ...days('2026-12-16'), title: 'Call', time: '14:30' },
      { ...days('2026-12-28', '2027-01-05'), title: 'Test', time: undefined },
    ];
    expect(plain(scheduleMarkdown(schedule({ items })))).toBe(
      [
        '### Plan · Month · December 1 – 31, 2026',
        '',
        '- **December 4 – 10** Design',
        '- **December 16, 14:30** Call',
        '- **December 28, 2026 – January 5, 2027** Test',
      ].join('\n'),
    );
  });

  it('is written in the language of the reader', () => {
    const items = [{ ...days('2026-12-16'), title: '회의', time: undefined }];
    expect(plain(scheduleMarkdown(schedule({ items, locale: 'ko', subject: ['계획'] })))).toBe(
      '### 계획 · 2026년 12월 1일~31일\n\n- **12월 16일** 회의',
    );
  });

  it('lets no title break its line or be read as a mark', () => {
    const items = [
      { ...days('2026-12-16'), title: '# not\na [heading](x) | <b>', time: undefined },
    ];
    expect(scheduleMarkdown(schedule({ items })).split('\n').at(-1)).toBe(
      '- **December 16** # not a \\[heading\\](x) \\| \\<b>',
    );
  });

  it('says so where no card has a day in view', () => {
    expect(scheduleMarkdown(schedule()).split('\n').at(-1)).toBe('No dated cards.');
  });
});

describe('the cards with a day in view', () => {
  it('are those that overlap it at either end, the earliest first and then the longest', () => {
    const spans = [
      { id: 'after', ...days('2027-01-01') },
      { id: 'short', ...days('2026-12-04') },
      { id: 'long', ...days('2026-12-04', '2026-12-09') },
      { id: 'over the end', ...days('2026-12-31', '2027-02-01') },
      { id: 'over the start', ...days('2026-11-20', '2026-12-01') },
      { id: 'before', ...days('2026-11-30') },
    ];
    const window = days('2026-12-01', '2026-12-31');
    expect(spansWithin(spans, window).map(({ id }) => id)).toEqual([
      'over the start',
      'long',
      'short',
      'over the end',
    ]);
  });
});

describe('the days of a chart in sight', () => {
  const axis: Axis = {
    zoom: 'week',
    first: day('2026-12-01'),
    last: day('2026-12-28'),
    days: 28,
    dayWidth: 2,
    width: 56,
  };

  it('are those whose middle is', () => {
    // From the middle of the 3rd (4 + 1) to the middle of the 8th (14 + 1).
    expect(daysInSight(axis, 5, 10)).toEqual(days('2026-12-03', '2026-12-08'));
    expect(daysInSight(axis, 5.1, 9.8)).toEqual(days('2026-12-04', '2026-12-07'));
  });

  it('stop at the ends of the axis, and are none without room', () => {
    expect(daysInSight(axis, 0, 200)).toEqual(days('2026-12-01', '2026-12-28'));
    expect(daysInSight(axis, 0, 0)).toBeUndefined();
    expect(daysInSight(axis, 5.1, 1)).toBeUndefined();
  });
});
