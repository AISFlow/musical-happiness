/**
 * Where the marks of the insights' charts go: horizontal bars (stacked where
 * a row has several parts) and a donut. The charts are drawn at the width of
 * their box, in pixels, so their words keep their size on a phone and in a
 * saved SVG alike; only the geometry is worked out here, from numbers.
 *
 * Marks follow one spec: a bar at most 20 px thick in a row of 44 (a finger's
 * height, and the row is what is pressed), square at the baseline and
 * rounded 4 px at its end; touching parts parted by a 2 px gap of the
 * surface. A label too long for its column is cut with "…" and given whole
 * to a screen reader and the tooltip; widths are estimated (a wide character,
 * Hangul or Han, as 1 em; any other as 0.6 em), as the chart has to be laid
 * out before it is drawn.
 */

/** One row of a bar chart: one bar, or several parts stacked into one. */
export interface BarInput {
  key: string;
  label: string;
  parts: { key: string; label: string; count: number; color: string }[];
}

export interface BarPart {
  key: string;
  label: string;
  count: number;
  color: string;
  x: number;
  width: number;
}

export interface BarRowLayout {
  key: string;
  label: string;
  /** The label as it fits its column. */
  shown: string;
  total: number;
  /** The top of the row. */
  y: number;
  parts: BarPart[];
  /** Where the total is written, after the bar. */
  valueX: number;
}

export interface BarLayout {
  width: number;
  height: number;
  /** The column of the labels, right-aligned at `labelWidth`. */
  labelWidth: number;
  /** Where the bars start, and the most a bar may reach. */
  plotX: number;
  plotWidth: number;
  rowHeight: number;
  barHeight: number;
  rows: BarRowLayout[];
}

export const ROW_HEIGHT = 44;
export const BAR_HEIGHT = 20;
export const FONT_SIZE = 13;
/** The surface gap between touching parts. */
const GAP = 2;
/** Room for the total after the longest bar. */
const VALUE_ROOM = 48;
const PADDING = 8;

/** Whether a character is drawn about as wide as it is tall (Hangul, Han, kana, full width). */
const WIDE = /[ᄀ-ᅟ⺀-꓏가-힣豈-﫿︰-﹏＀-｠￠-￦]/u;

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

/** The characters of `text` as a reader sees them: an emoji of several code points is one. */
const charactersOf = (text: string): string[] =>
  Array.from(graphemes.segment(text), (part) => part.segment);

/** An estimate of how wide `text` is drawn at `fontSize` pixels. */
export function textWidth(text: string, fontSize = FONT_SIZE): number {
  let ems = 0;
  for (const character of charactersOf(text)) ems += WIDE.test(character) ? 1 : 0.6;
  return ems * fontSize;
}

/** `text`, cut with "…" so that it fits `room` pixels at `fontSize`; never inside a character. */
export function fitLabel(text: string, room: number, fontSize = FONT_SIZE): string {
  if (textWidth(text, fontSize) <= room) return text;
  let kept = '';
  for (const character of charactersOf(text)) {
    if (textWidth(`${kept}${character}…`, fontSize) > room) break;
    kept += character;
  }
  return `${kept.trimEnd()}…`;
}

/** The parts of a row laid along `plotWidth` for a scale whose end is `most`. */
function placeParts(input: BarInput, plotX: number, plotWidth: number, most: number): BarPart[] {
  const parts: BarPart[] = [];
  let x = plotX;
  for (const part of input.parts) {
    if (part.count <= 0) continue;
    const full = most === 0 ? 0 : (part.count / most) * plotWidth;
    // Every part shows, however small; the gap is taken out of the part after which it falls.
    const width = Math.max(2, full - (parts.length > 0 ? GAP : 0));
    const start = parts.length > 0 ? x + GAP : x;
    parts.push({ ...part, x: start, width });
    x = start + width;
  }
  return parts;
}

/**
 * The layout of a bar chart `width` pixels wide: the labels in a column of
 * at most 40 % of it (and 168 px), the bars after it, each row's total after
 * its bar.
 */
export function barLayout(inputs: readonly BarInput[], width: number): BarLayout {
  const usable = Math.max(160, Math.floor(width));
  const longest = Math.max(0, ...inputs.map((input) => textWidth(input.label)));
  const labelWidth = Math.min(Math.ceil(longest) + PADDING, Math.floor(usable * 0.4), 168);
  const plotX = labelWidth + PADDING;
  const plotWidth = Math.max(24, usable - plotX - VALUE_ROOM);
  const totals = inputs.map((input) =>
    input.parts.reduce((sum, part) => sum + Math.max(0, part.count), 0),
  );
  const most = Math.max(0, ...totals);
  const rows = inputs.map((input, at): BarRowLayout => {
    const parts = placeParts(input, plotX, plotWidth, most);
    const end = parts.at(-1);
    return {
      key: input.key,
      label: input.label,
      shown: fitLabel(input.label, labelWidth - 4),
      total: totals[at] ?? 0,
      y: at * ROW_HEIGHT,
      parts,
      valueX: (end ? end.x + end.width : plotX) + 6,
    };
  });
  return {
    width: usable,
    height: Math.max(ROW_HEIGHT, rows.length * ROW_HEIGHT),
    labelWidth,
    plotX,
    plotWidth,
    rowHeight: ROW_HEIGHT,
    barHeight: BAR_HEIGHT,
    rows,
  };
}

/**
 * The outline of a bar: square at its start (the baseline), rounded `radius`
 * at its end where `roundEnd`; a part between others is square at both.
 */
export function barPath(
  x: number,
  y: number,
  width: number,
  height: number,
  roundEnd: boolean,
  radius = 4,
): string {
  const r = roundEnd ? Math.min(radius, width / 2, height / 2) : 0;
  const right = x + width;
  return [
    `M${x},${y}`,
    `H${right - r}`,
    r > 0 ? `A${r},${r} 0 0 1 ${right},${y + r}` : '',
    `V${y + height - r}`,
    r > 0 ? `A${r},${r} 0 0 1 ${right - r},${y + height}` : '',
    `H${x}`,
    'Z',
  ]
    .filter(Boolean)
    .join(' ');
}

// ---------------------------------------------------------------------- donut

export interface DonutSlice {
  key: string;
  label: string;
  count: number;
  color: string;
  /** The share of the whole, 0 to 1. */
  share: number;
  path: string;
}

const round = (value: number): number => Math.round(value * 100) / 100;

function point(cx: number, cy: number, r: number, angle: number): string {
  return `${round(cx + r * Math.sin(angle))},${round(cy - r * Math.cos(angle))}`;
}

/** The ring between radii `inner` and `outer` from angle `from` to `to` (radians, clockwise from 12). */
export function arcPath(
  cx: number,
  cy: number,
  outer: number,
  inner: number,
  from: number,
  to: number,
): string {
  const sweep = to - from;
  if (sweep >= Math.PI * 2 - 1e-9) {
    // A whole ring: two halves, as one arc cannot end where it starts.
    return [
      `M${point(cx, cy, outer, 0)}`,
      `A${outer},${outer} 0 1 1 ${point(cx, cy, outer, Math.PI)}`,
      `A${outer},${outer} 0 1 1 ${point(cx, cy, outer, 0)}`,
      `M${point(cx, cy, inner, 0)}`,
      `A${inner},${inner} 0 1 0 ${point(cx, cy, inner, Math.PI)}`,
      `A${inner},${inner} 0 1 0 ${point(cx, cy, inner, 0)}`,
      'Z',
    ].join(' ');
  }
  const large = sweep > Math.PI ? 1 : 0;
  return [
    `M${point(cx, cy, outer, from)}`,
    `A${outer},${outer} 0 ${large} 1 ${point(cx, cy, outer, to)}`,
    `L${point(cx, cy, inner, to)}`,
    `A${inner},${inner} 0 ${large} 0 ${point(cx, cy, inner, from)}`,
    'Z',
  ].join(' ');
}

/** The slices of a donut centred at (`cx`, `cy`): one per part with cards, in their order. */
export function donutSlices(
  parts: readonly { key: string; label: string; count: number; color: string }[],
  cx: number,
  cy: number,
  outer: number,
  inner: number,
): DonutSlice[] {
  const shown = parts.filter((part) => part.count > 0);
  const whole = shown.reduce((sum, part) => sum + part.count, 0);
  let angle = 0;
  return shown.map((part) => {
    const share = whole === 0 ? 0 : part.count / whole;
    const from = angle;
    angle += share * Math.PI * 2;
    return { ...part, share, path: arcPath(cx, cy, outer, inner, from, angle) };
  });
}

/**
 * At most `most` parts for a donut: the largest, in their order, and the
 * rest folded into one named `other`, so that no colour has to repeat.
 */
export function foldParts(
  parts: readonly { key: string; label: string; count: number; color: string }[],
  most: number,
  other: string,
): { key: string; label: string; count: number; color: string; folded: string[] }[] {
  const shown = parts.filter((part) => part.count > 0);
  if (shown.length <= most) return shown.map((part) => ({ ...part, folded: [part.key] }));
  const kept = new Set(
    [...shown]
      .sort((one, two) => two.count - one.count)
      .slice(0, most - 1)
      .map((part) => part.key),
  );
  const rest = shown.filter((part) => !kept.has(part.key));
  return [
    ...shown.filter((part) => kept.has(part.key)).map((part) => ({ ...part, folded: [part.key] })),
    {
      key: 'other',
      label: other,
      count: rest.reduce((sum, part) => sum + part.count, 0),
      color: 'input-border',
      folded: rest.map((part) => part.key),
    },
  ];
}

/** Distinct tokens, in a fixed order, for parts with no colour of their own (people). */
export const SERIES_COLORS = [
  'option-blue',
  'option-orange',
  'option-purple',
  'option-green',
  'option-pink',
  'option-yellow',
  'option-brown',
  'option-red',
] as const;

// --------------------------------------------------------------------- legend

export interface LegendItem {
  key: string;
  label: string;
  color: string;
}

export interface LegendPlace extends LegendItem {
  shown: string;
  x: number;
  y: number;
}

/** A legend's line height, and the side of its swatches. */
export const LEGEND_LINE = 20;
export const SWATCH = 10;

/** Legend items flowed into lines `width` pixels wide; `height` is what the lines take. */
export function legendLayout(
  items: readonly LegendItem[],
  width: number,
): { places: LegendPlace[]; height: number } {
  const places: LegendPlace[] = [];
  let x = 0;
  let line = 0;
  for (const item of items) {
    const shown = fitLabel(item.label, Math.max(40, width - SWATCH - 6));
    const room = SWATCH + 6 + textWidth(shown) + 16;
    if (x > 0 && x + room > width) {
      x = 0;
      line += 1;
    }
    places.push({ ...item, shown, x, y: line * LEGEND_LINE });
    x += room;
  }
  return { places, height: items.length === 0 ? 0 : (line + 1) * LEGEND_LINE };
}

// --------------------------------------------------------------- donut layout

export interface DonutLegendRow {
  key: string;
  shown: string;
  color: string;
  x: number;
  y: number;
  /** Where the count and share are written, right-aligned. */
  valueX: number;
}

export interface DonutLayout {
  width: number;
  height: number;
  cx: number;
  cy: number;
  outer: number;
  inner: number;
  rows: DonutLegendRow[];
}

/** Rows of the donut's legend: one per part, a finger's height each. */
const DONUT_ROW = ROW_HEIGHT;

/**
 * A donut and its legend `width` pixels wide: side by side where there is
 * room for both (480 px), else the legend under the donut.
 */
export function donutLayout(
  parts: readonly { key: string; label: string; color: string }[],
  width: number,
): DonutLayout {
  const usable = Math.max(200, Math.floor(width));
  const side = usable >= 480;
  const outer = side ? 96 : Math.min(96, Math.floor(usable / 2) - 8);
  const inner = Math.round(outer * 0.6);
  const legendX = side ? outer * 2 + 32 : 0;
  const legendWidth = usable - legendX;
  const top = side ? 0 : outer * 2 + 16;
  const valueRoom = 96;
  const rows = parts.map((part, at) => ({
    key: part.key,
    shown: fitLabel(part.label, legendWidth - SWATCH - 8 - valueRoom),
    color: part.color,
    x: legendX,
    y: top + at * DONUT_ROW,
    valueX: usable - 4,
  }));
  const legendHeight = top + parts.length * DONUT_ROW;
  return {
    width: usable,
    height: Math.max(outer * 2 + 8, legendHeight),
    cx: side ? outer + 4 : usable / 2,
    cy: outer + 4,
    outer,
    inner,
    rows,
  };
}
