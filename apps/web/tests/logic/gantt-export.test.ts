// @vitest-environment jsdom
/**
 * A Gantt chart as files (lib/logic/gantt-export.ts): the words of a card stay words
 * in the picture, and no cell runs in a spreadsheet.
 */
import { describe, expect, it } from 'vitest';

import { csvText } from '$lib/logic/csv.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import {
  chartSvg,
  scheduleRows,
  type ChartPicture,
  type PictureArrow,
  type PictureBar,
  type ScheduleRow,
} from '$lib/logic/gantt-export.ts';

const PAINT = {
  background: 'white',
  foreground: 'black',
  muted: 'gray',
  border: 'silver',
  primary: 'navy',
  primaryForeground: 'ivory',
  destructive: 'red',
};
const box = (x: number, width: number) => ({ x, width, fromBefore: false, toAfter: false });
const bar = (title: string, over: Partial<PictureBar> = {}): PictureBar => ({
  title,
  box: box(2, 10),
  milestone: false,
  outlined: false,
  was: undefined,
  ...over,
});
const HOSTILE = `</text><script>alert("1")</script> & 'x' ]]> <a href="javascript:1">\u0000\uD800 끝`;

function drawn(over: Partial<ChartPicture>): Document {
  const picture: ChartPicture = {
    title: 'Plan',
    notes: [],
    heading: 'Name',
    width: 40,
    upper: [{ x: 0, width: 40, name: '2026' }],
    lower: [{ x: 0, width: 20, name: 'Q3' }],
    lines: [20],
    todayX: 5,
    rows: [],
    arrows: [],
    ...over,
  };
  const svg = new DOMParser().parseFromString(chartSvg(picture, PAINT), 'image/svg+xml');
  expect(svg.querySelector('parsererror')).toBeNull();
  return svg;
}

describe('the picture of a chart', () => {
  it('keeps the words of a card as words: nothing in it runs, links or loads', () => {
    const svg = drawn({
      title: HOSTILE,
      notes: [HOSTILE],
      rows: [{ group: HOSTILE }, bar(HOSTILE), bar(HOSTILE, { milestone: true })],
    });
    const names = new Set([...svg.querySelectorAll('*')].map((element) => element.localName));
    expect([...names].sort()).toEqual(['line', 'polygon', 'rect', 'svg', 'text', 'title']);
    const said = [...svg.querySelectorAll('text')].map((element) => element.textContent);
    // The title, the note, three rows and the label of either bar; what XML cannot hold is replaced.
    const whole = said.filter((text) =>
      text.startsWith('</text><script>alert("1")</script> & \'x\''),
    );
    expect(whole).toHaveLength(7);
    expect(new Set(whole).size).toBe(1);
    expect(whole[0]).toMatch(/끝$/);
  });

  it('draws a bar, a milestone, where a card was, and the arrows of the critical path', () => {
    const arrow: PictureArrow = {
      points: [
        [12, 0.5],
        [14, 1.5],
      ],
      kind: 'fs',
      late: false,
      loop: false,
      critical: false,
    };
    const svg = drawn({
      rows: [
        bar('Off', { outlined: true, was: box(1, 10) }),
        bar('Day', { milestone: true }),
        bar('Thin', { box: box(3, 1) }),
      ],
      arrows: [
        arrow,
        { ...arrow, critical: true },
        { ...arrow, late: true },
        { ...arrow, loop: true },
      ],
    });
    const all = (selector: string, name: string) =>
      [...svg.querySelectorAll(selector)].map((element) => element.getAttribute(name));
    expect(all('rect', 'fill')).toEqual(['white', 'gray', 'white', 'navy']);
    expect(all('polyline', 'stroke')).toEqual(['gray', 'black', 'red', 'red']);
    expect(all('polyline', 'stroke-dasharray')).toEqual([null, null, '6 4', '1 4']);
    // In pixels, right of the titles and below the axis.
    expect(all('polyline', 'points')[0]).toBe('432,120 464,152');
    // A bar too narrow for its title has it in its row alone.
    const said = [...svg.querySelectorAll('text')].map((element) => element.textContent);
    expect(
      ['Off', 'Day', 'Thin'].map((word) => said.filter((text) => text === word).length),
    ).toEqual([2, 2, 1]);
  });
});

describe('a card the axis cuts, in the picture', () => {
  const [stub, whole] = [box(39.5, 0.5), box(2, 10)];
  const shapes = (over: Partial<PictureBar>): string[] =>
    [...drawn({ rows: [bar('Card', over)] }).querySelectorAll('polygon')].map(
      (element) => element.getAttribute('points') ?? '',
    );

  it.each<[string, Partial<PictureBar>, string[]]>([
    ['nowhere', { box: whole }, []],
    [
      'before it',
      { box: { ...whole, fromBefore: true } },
      ['280,130 272,120 280,110 432,110 432,130'],
    ],
    ['after it', { box: { ...stub, toAfter: true } }, ['872,130 872,110 872,110 880,120 872,130']],
    [
      'before it in the baseline',
      { was: { ...whole, fromBefore: true } },
      ['272,132.5 279,129 279,136'],
    ],
    [
      'after it in the baseline',
      { was: { ...stub, toAfter: true } },
      ['880,132.5 873,129 873,136'],
    ],
  ])('ends in a point that way: %s', (_, over, expected) => {
    expect(shapes(over)).toEqual(expected);
  });

  it('has its dates in its row, whole, however wide they make the column', () => {
    const dates = '2029-03-01 – 2029-03-04 · Baseline: 2031-05-01 – 2031-05-02';
    const svg = drawn({ rows: [bar('Card', { box: { ...stub, toAfter: true }, dates })] });
    const text = [...svg.querySelectorAll('text')].find(({ textContent }) => textContent === dates);
    const room = Number(text?.parentElement?.getAttribute('width'));
    expect(room).toBeGreaterThanOrEqual(dates.length * 6);
    // The axis begins right of the column.
    expect(
      Number(svg.querySelector('polygon')?.getAttribute('points')?.split(',')[0]),
    ).toBeGreaterThan(room);
  });
});

describe('the rows of a chart', () => {
  const HEADINGS = ['Title', 'Start', 'End', 'Duration', 'Milestone', 'Critical', 'Slack', 'Slip'];
  const row = (over: Partial<ScheduleRow>): ScheduleRow => ({
    title: 'Card',
    first: '2026-12-30' as CalendarDate,
    last: '2027-01-02' as CalendarDate,
    milestone: false,
    critical: undefined,
    slack: undefined,
    slip: undefined,
    ...over,
  });
  const cells = (over: Partial<ScheduleRow>): string => {
    const text = csvText(scheduleRows([row(over)], { headings: HEADINGS, yes: 'Yes', no: 'No' }));
    expect(text.startsWith('\uFEFF"Title","Start","End","Duration",')).toBe(true);
    return text.slice(text.indexOf('\r\n') + 2);
  };

  it.each<[Partial<ScheduleRow>, string]>([
    [{ critical: true, slack: 0, slip: 3 }, '"No","Yes",0,3'],
    [{ critical: false, slack: 12, slip: -2 }, '"No","No",12,-2'],
    [{ milestone: true }, '"Yes",,,'],
  ])('count days as numbers, and leave empty what is not known', (over, expected) => {
    expect(cells(over).trimEnd()).toBe(`"Card","2026-12-30","2027-01-02",4,${expected}`);
  });

  it.each([
    ['=1+1', `"'=1+1"`],
    ['+cmd', `"'+cmd"`],
    ['-2+3', `"'-2+3"`],
    ['@SUM(A1)', `"'@SUM(A1)"`],
    ['\t=1', `"'\t=1"`],
    ['  \r\n=1', `"'  \r\n=1"`],
    ['"a", b\nc', '"""a"", b\nc"'],
    ['일정 A', '"일정 A"'],
  ])('hold the title %j as text', (title, expected) => {
    expect(cells({ title }).startsWith(`${expected},"2026-12-30"`)).toBe(true);
  });
});
