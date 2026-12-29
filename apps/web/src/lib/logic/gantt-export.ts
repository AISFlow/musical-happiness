/**
 * A Gantt chart as files: a picture of its own (SVG) and rows for a spreadsheet
 * (written by csv.ts, which guards a text a spreadsheet would run).
 *
 * The picture is drawn from the days and not from the screen, whole, however
 * little of it is in sight. It names nothing outside itself (no font, no
 * picture, no style sheet, no script), and every word of a card goes through
 * `escapeXml`. Its colors are the caller's, as plain values. A title too long
 * for its column is cut by the edge of the column, and is there whole. A bar that
 * goes on outside the days drawn ends in a point that way, and its row says its
 * dates: at the edge it would else read as a card of the last day drawn.
 */
import type { ExportCell } from './properties.ts';
import { daysBetween } from './dates.ts';
import type { Days } from './dependencies.ts';
import type { Arrow, Point } from './gantt-arrows.ts';
import type { BarBox, Tick } from './gantt.ts';
import { escapeXml, XML_DECLARATION } from './xml.ts';

// ---------------------------------------------------------------- picture

/** The colors of the theme the picture is drawn in, as `#rrggbb`. */
export interface ChartPaint {
  background: string;
  foreground: string;
  muted: string;
  border: string;
  primary: string;
  primaryForeground: string;
  destructive: string;
}

/** A mark of the axis and what it says. */
export type NamedTick = Pick<Tick, 'x' | 'width'> & { name: string };

export interface PictureBar {
  title: string;
  box: BarBox;
  milestone: boolean;
  /** Drawn as an outline: a card off the critical path, while that is shown. */
  outlined: boolean;
  /** Where it was in the baseline, if it has moved since. */
  was: BarBox | undefined;
  /** Its dates in words, where the axis cuts it or where it was. */
  dates?: string;
}

export interface PictureArrow extends Pick<Arrow, 'points' | 'kind' | 'late' | 'loop'> {
  critical: boolean;
}

export interface ChartPicture {
  title: string;
  /** What the row above the chart says of the plan. */
  notes: readonly string[];
  /** The heading of the column of titles. */
  heading: string;
  /** In rem, as everything across the chart is. */
  width: number;
  upper: readonly NamedTick[];
  lower: readonly NamedTick[];
  lines: readonly number[];
  todayX: number;
  /** From the top: the heading of a group by its name alone, or a card. */
  rows: readonly (PictureBar | { group: string })[];
  arrows: readonly PictureArrow[];
}

/** Pixels: a rem, a row, and the bar in it. */
const REM = 16;
const ROW = 32;
const BAR = 20;
/** The column of titles; as wide as the longest dates it says, at some 7 pixels a letter. */
const TITLES = 240;
const LETTER = 7;
const CAPTION = 56;
const HEAD = 48;
const TOP = CAPTION + HEAD;
const PAD = 12;
const FONT = 'system-ui, -apple-system, "Segoe UI", "Noto Sans", "Noto Sans KR", sans-serif';
/** No wider a bar has its title in it. */
const LABEL_MIN = 48;

type Attributes = Readonly<Record<string, string | number | undefined>>;

/** One element, its attributes and what is in it: `inner` is markup already. */
function tag(name: string, attributes: Attributes, inner = ''): string {
  const written = Object.entries(attributes)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => {
      const text = typeof value === 'number' ? String(rounded(value)) : value;
      return ` ${key}="${escapeXml(text ?? '')}"`;
    })
    .join('');
  return inner === '' ? `<${name}${written}/>` : `<${name}${written}>${inner}</${name}>`;
}

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** `text` on one line in the middle of `box`, which cuts what does not fit. */
function words(text: string, box: Box, style: Attributes): string {
  const line = tag('text', { x: 0, y: box.height / 2, dy: '0.35em', ...style }, escapeXml(text));
  return tag('svg', { ...box, width: Math.max(1, box.width) }, line);
}

/** To a hundredth of a pixel. */
const rounded = (value: number): number => Math.round(value * 100) / 100;
const corners = (points: readonly Point[]): string =>
  points.map((at) => at.map(rounded).join(',')).join(' ');

/** Where a place on the axis is on the paper: right of the titles. */
type Across = (rem: number) => number;
const down = (row: number): number => TOP + row * ROW;

function drawnAxis(
  picture: ChartPicture,
  paint: ChartPaint,
  across: Across,
  height: number,
): string[] {
  const { upper, lower, lines, todayX } = picture;
  const half = HEAD / 2;
  const rule = (x: number, y: number, stroke: string, width = 1): string =>
    tag('line', { x1: x, x2: x, y1: y, y2: height, stroke, 'stroke-width': width });
  const marks = (ticks: readonly NamedTick[], y: number, fill: string): string[] =>
    ticks.map(({ x, width, name }) =>
      words(name, { x: across(x) + 4, y, width: width * REM - 4, height: half }, { fill }),
    );
  return [
    ...lines.map((x) => rule(across(x), CAPTION + half, paint.border)),
    ...upper.filter(({ x }) => x > 0).map(({ x }) => rule(across(x), CAPTION, paint.border)),
    ...marks(upper, CAPTION, paint.foreground),
    ...marks(lower, CAPTION + half, paint.muted),
    rule(across(todayX), TOP, paint.primary, 2),
  ];
}

function drawnArrow(arrow: PictureArrow, paint: ChartPaint, across: Across): string {
  const { points, kind, late, loop, critical } = arrow;
  const drawn = points.map(([x, y]): Point => [across(x), down(y)]);
  const [x, y] = drawn.at(-1) ?? [0, 0];
  const back = kind === 'ff' || kind === 'sf' ? x + 6 : x - 6;
  const color = late || loop ? paint.destructive : critical ? paint.foreground : paint.muted;
  const line = tag('polyline', {
    points: corners(drawn),
    fill: 'none',
    stroke: color,
    'stroke-width': critical ? 2.5 : 1.5,
    'stroke-dasharray': late ? '6 4' : loop ? '1 4' : undefined,
  });
  const head = corners([
    [x, y],
    [back, y - 4],
    [back, y + 4],
  ]);
  return line + tag('polygon', { points: head, fill: color });
}

/** A bar in `box`, with a point for each end that goes on outside the axis. */
function drawnBlock(
  { x, y, width, height }: Box,
  { fromBefore, toAfter }: BarBox,
  look: Attributes,
): string {
  if (!fromBefore && !toAfter) return tag('rect', { x, y, width, height, rx: 4, ...look });
  const point = Math.min(8, width / (fromBefore && toAfter ? 2 : 1));
  const [middle, right, bottom] = [y + height / 2, x + width, y + height];
  const left: Point[] = fromBefore
    ? [
        [x + point, bottom],
        [x, middle],
        [x + point, y],
      ]
    : [
        [x, bottom],
        [x, y],
      ];
  const end: Point[] = toAfter
    ? [
        [right - point, y],
        [right, middle],
        [right - point, bottom],
      ]
    : [
        [right, y],
        [right, bottom],
      ];
  return tag('polygon', { points: corners([...left, ...end]), ...look });
}

/** The line where a card was in the baseline, with a point where it was outside the axis. */
function drawnGhost(was: BarBox, top: number, paint: ChartPaint, across: Across): string {
  const [x, width, middle] = [across(was.x), was.width * REM, top + ROW - 3.5];
  const look = { fill: paint.muted, 'fill-opacity': 0.6 };
  const point = (tip: number, back: number): string =>
    tag('polygon', {
      points: corners([
        [tip, middle],
        [back, middle - 3.5],
        [back, middle + 3.5],
      ]),
      ...look,
    });
  return [
    tag('rect', { x, y: middle - 1.5, width, height: 3, rx: 1.5, ...look }),
    was.fromBefore ? point(x, x + 7) : '',
    was.toAfter ? point(x + width, x + width - 7) : '',
  ].join('');
}

function drawnBar(bar: PictureBar, top: number, paint: ChartPaint, across: Across, end: number) {
  const { title, box, milestone, outlined, was } = bar;
  const [x, width, middle] = [across(box.x), box.width * REM, top + ROW / 2];
  const look = {
    fill: outlined ? paint.background : paint.primary,
    stroke: outlined ? paint.muted : paint.primary,
  };
  const ghost = was ? drawnGhost(was, top, paint, across) : '';
  if (milestone) {
    const center = x + width / 2;
    const points = corners([
      [center, middle - 8],
      [center + 8, middle],
      [center, middle + 8],
      [center - 8, middle],
    ]);
    const beside = { x: center + 14, y: top, width: end - center - 14, height: ROW };
    const label = beside.width > 24 ? words(title, beside, { fill: paint.foreground }) : '';
    return ghost + tag('polygon', { points, ...look }) + label;
  }
  const block = { x, y: middle - BAR / 2, width, height: BAR };
  // Clear of the points at its ends.
  const [before, after] = [box.fromBefore ? 10 : 6, box.toAfter ? 10 : 6];
  const inside = { ...block, x: x + before, width: width - before - after };
  const label =
    width >= LABEL_MIN
      ? words(title, inside, { fill: outlined ? paint.foreground : paint.primaryForeground })
      : '';
  return ghost + drawnBlock(block, box, look) + label;
}

/** The chart as the text of an SVG file. */
export function chartSvg(picture: ChartPicture, paint: ChartPaint): string {
  const { title, notes, heading, rows, arrows } = picture;
  const datesOf = (row: ChartPicture['rows'][number]): string =>
    ('dates' in row && row.dates) || '';
  const longest = rows.reduce((most, row) => Math.max(most, datesOf(row).length), 0);
  const titles = Math.max(TITLES, longest * LETTER + 2 * PAD);
  const across: Across = (rem) => titles + rem * REM;
  const [width, height] = [across(picture.width), down(rows.length)];
  const column = (y: number, tall = ROW): Box => ({
    x: PAD,
    y,
    width: titles - 2 * PAD,
    height: tall,
  });
  const rule = (y: number): string =>
    tag('line', { x1: 0, x2: width, y1: y, y2: y, stroke: paint.border });
  const named = rows.map((row, at) => {
    const [group, dates, top] = ['group' in row, datesOf(row), down(at)];
    const style = { fill: paint.foreground, 'font-weight': group ? 600 : undefined };
    const name = 'group' in row ? row.group : row.title;
    const under = dates
      ? words(dates, column(top + 16, 14), { fill: paint.muted, 'font-size': 10 })
      : '';
    return words(name, column(top, dates ? 18 : ROW), style) + under + rule(down(at + 1));
  });
  const caption = (text: string, y: number, style: Attributes): string =>
    words(text, { x: PAD, y, width: width - 2 * PAD, height: 24 }, style);
  const drawn = [
    tag('title', {}, escapeXml(title)),
    tag('rect', { width, height, fill: paint.background }),
    caption(title, 4, { fill: paint.foreground, 'font-size': 15, 'font-weight': 600 }),
    caption(notes.join(' · '), 28, { fill: paint.muted }),
    words(heading, column(CAPTION + HEAD / 2, HEAD / 2), { fill: paint.muted }),
    ...drawnAxis(picture, paint, across, height),
    rule(TOP),
    ...named,
    ...arrows.map((arrow) => drawnArrow(arrow, paint, across)),
    ...rows.map((row, at) => ('group' in row ? '' : drawnBar(row, down(at), paint, across, width))),
  ];
  const root = {
    xmlns: 'http://www.w3.org/2000/svg',
    role: 'img',
    width,
    height,
    viewBox: `0 0 ${Math.ceil(width)} ${height}`,
    'font-family': FONT,
    'font-size': 12,
  };
  return `${XML_DECLARATION}\n${tag('svg', root, drawn.filter(Boolean).join('\n'))}\n`;
}

// ------------------------------------------------------------------- rows

/** A card as a row says it. What is undefined is not known of the card: its cell is empty. */
export interface ScheduleRow extends Days {
  title: string;
  milestone: boolean;
  /** On a loop, or on a chart that reads no dependencies: undefined. */
  critical: boolean | undefined;
  /** On no chain of dependencies: undefined. */
  slack: number | undefined;
  /** Not in the baseline, or there is none: undefined. */
  slip: number | undefined;
}

export interface ScheduleWords {
  /** Title, start, end, duration, milestone, critical path, slack, baseline slip. */
  headings: readonly string[];
  yes: string;
  no: string;
}

/** A heading row and a row a card. Counts of days are numbers, for the spreadsheet to add up. */
export function scheduleRows(
  cards: readonly ScheduleRow[],
  { headings, yes, no }: ScheduleWords,
): ExportCell[][] {
  const said = (value: boolean): string => (value ? yes : no);
  const rows = cards.map((card): ExportCell[] => [
    card.title,
    card.first,
    card.last,
    daysBetween(card.first, card.last) + 1,
    said(card.milestone),
    card.critical === undefined ? '' : said(card.critical),
    card.slack ?? '',
    card.slip ?? '',
  ]);
  return [[...headings], ...rows];
}
