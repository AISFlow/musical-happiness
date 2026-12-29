/**
 * The recap of a catalog as things to keep and pass on: a poster, one SVG file of its own, and
 * a few lines of Markdown.
 *
 * The poster names nothing outside itself (no font, picture, style sheet, script or link), so
 * it is the same wherever it is opened, and a browser lets a PNG be made of it. Every word goes
 * through `escapeXml`, and is cut by its room: a title of any length leaves the drawing as it
 * is. Its words and its colors are the caller's, so that it is drawn without a page.
 */
import { escapeXml, XML_DECLARATION } from '$lib/logic/xml.ts';
import type { CatalogRecap } from '$lib/state/catalog-types.ts';

import { plain, plainStart } from './catalog-export.ts';
import { barShares, recapPlaces, starsNumber, starsText } from './catalog.ts';

/** The size of the poster, in its own units: upright, as a phone and a feed show it. */
export const POSTER = { width: 1080, height: 1350 } as const;

/** The colors of the theme the poster is drawn in, as plain values. */
export interface PosterPaint {
  background: string;
  foreground: string;
  muted: string;
  /** Under a figure, and where a bar would be. */
  tile: string;
  bar: string;
  brand: string;
}

/** What the poster and the Markdown say in the reader's language. */
export interface RecapWords {
  /** The catalog, or all of them. */
  title: string;
  /** The year, or all time. */
  period: string;
  total: string;
  average: string;
  placed: string;
  photos: string;
  months: string;
  ratings: string;
  best: string;
  regions: string;
}

type Attributes = Readonly<Record<string, string | number | undefined>>;

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

const FONT = 'system-ui, -apple-system, "Segoe UI", "Noto Sans", "Noto Sans KR", sans-serif';
const MARGIN = 72;
const INNER = POSTER.width - 2 * MARGIN;
const GAP = 20;
const ROW = 52;
/** How wide a bold digit is, as a share of its size, in the widest fonts a system has for its own. */
const DIGIT = 0.72;

/** Letters drawn about as wide as they are tall. */
const WIDE =
  /[\p{Script=Hangul}\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Extended_Pictographic}\uff00-\uff60]/u;
const letters = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

const rounded = (value: number): number => Math.round(value * 100) / 100;

/** One element, its attributes and what is in it: `inner` is markup already. */
function tag(name: string, attributes: Attributes, inner = ''): string {
  const written = Object.entries(attributes)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => {
      const text = typeof value === 'number' ? String(rounded(value)) : (value ?? '');
      return ` ${key}="${escapeXml(text)}"`;
    })
    .join('');
  return inner === '' ? `<${name}${written}/>` : `<${name}${written}>${inner}</${name}>`;
}

/** `text` on one line, cut with "…" to about `room` at `size`, never within a letter or an emoji. */
export function fitted(text: string, room: number, size: number): string {
  const line = text.replace(/\s+/g, ' ').trim();
  const parts = Array.from(letters.segment(line), ({ segment }) => segment);
  const widthOf = (letter: string): number => (WIDE.test(letter) ? 1 : 0.6) * size;
  if (parts.reduce((sum, letter) => sum + widthOf(letter), 0) <= room) return line;
  let kept = '';
  let left = room - size;
  for (const letter of parts) {
    left -= widthOf(letter);
    if (left < 0) break;
    kept += letter;
  }
  return `${kept.trimEnd()}…`;
}

/**
 * `text` in the middle of the height of `box`, which cuts what the estimate let past it. A count
 * is written smaller instead, and never cut: short of a digit, it would be another one.
 */
function words(
  text: string | number,
  box: Box,
  { size: most, anchor = 'start', ...style }: Attributes & { size: number; anchor?: string },
): string {
  const isCount = typeof text === 'number';
  const size = isCount ? Math.min(most, box.width / (DIGIT * String(text).length)) : most;
  const x = { start: 0, middle: box.width / 2, end: box.width }[anchor] ?? 0;
  const look = { x, y: box.height / 2, dy: '0.35em', 'font-size': size, 'text-anchor': anchor };
  const line = isCount ? String(text) : escapeXml(fitted(text, box.width, size));
  const overflow = isCount ? 'visible' : undefined;
  return tag('svg', { ...box, overflow }, tag('text', { ...look, ...style }, line));
}

function heading(text: string, x: number, y: number, width: number, paint: PosterPaint): string {
  return words(text, { x, y, width, height: 32 }, { size: 22, fill: paint.muted });
}

function drawnFigures(recap: CatalogRecap, said: RecapWords, paint: PosterPaint): string {
  const average = recap.averageRatingHalf;
  const figures = [
    [said.total, recap.totalCount],
    [said.average, average === null ? '–' : starsNumber(average)],
    [said.placed, recap.placedCount],
    [said.photos, recap.photoCount],
  ] as const;
  const width = (INNER - 3 * GAP) / 4;
  return figures
    .map(([name, value], at) => {
      const x = MARGIN + at * (width + GAP);
      const inside = { x: x + 20, width: width - 40 };
      return [
        tag('rect', { x, y: 292, width, height: 136, rx: 18, fill: paint.tile }),
        words(name, { ...inside, y: 308, height: 32 }, { size: 20, fill: paint.muted }),
        words(
          value,
          { ...inside, y: 346, height: 68 },
          { size: 52, 'font-weight': 700, fill: paint.foreground },
        ),
      ].join('');
    })
    .join('');
}

/** A bar for each of `counts`, its number over it and its name under it; none is a line. */
function drawnBars(
  counts: readonly number[],
  nameOf: (at: number) => string,
  top: number,
  paint: PosterPaint,
): string {
  const [tall, gap] = [128, 14];
  const width = (INNER - gap * (counts.length - 1)) / counts.length;
  const base = top + 28 + tall;
  const drawn = barShares(counts).map((share, at) => {
    const count = counts[at] ?? 0;
    const x = MARGIN + at * (width + gap);
    const height = count === 0 ? 3 : Math.max(6, (share / 100) * tall);
    const label = { x, width, height: 26 };
    return [
      tag('rect', {
        x,
        y: base - height,
        width,
        height,
        rx: count === 0 ? 1.5 : 4,
        fill: count === 0 ? paint.tile : paint.bar,
      }),
      count === 0
        ? ''
        : words(
            count,
            { ...label, y: base - height - 28 },
            { size: 18, anchor: 'middle', fill: paint.foreground },
          ),
      words(
        nameOf(at),
        { ...label, y: base + 6 },
        { size: 18, anchor: 'middle', fill: paint.muted },
      ),
    ].join('');
  });
  return drawn.join('');
}

/** Lines of a name and what is said of it at the end. */
function drawnRows(
  rows: readonly (readonly [name: string, end: string | number])[],
  { x, y, width }: Omit<Box, 'height'>,
  endWidth: number,
  paint: PosterPaint,
): string {
  return rows
    .map(([name, end], at) => {
      const line = { y: y + at * ROW, height: ROW };
      const rule = { x1: x, x2: x + width, y1: line.y, y2: line.y, stroke: paint.tile };
      return [
        tag('line', { ...rule, 'stroke-width': 2 }),
        words(
          name,
          { ...line, x, width: width - endWidth - 12 },
          { size: 24, fill: paint.foreground },
        ),
        words(
          end,
          { ...line, x: x + width - endWidth, width: endWidth },
          { size: 22, anchor: 'end', fill: paint.muted },
        ),
      ].join('');
    })
    .join('');
}

/**
 * The poster as the text of an SVG file. `scale` makes it larger without drawing another: a
 * browser makes dots of an SVG at the size it says it has.
 */
export function recapPosterSvg(
  recap: CatalogRecap,
  said: RecapWords,
  paint: PosterPaint,
  scale = 1,
): string {
  const { width, height } = POSTER;
  const line = (y: number, tall: number): Box => ({ x: MARGIN, y, width: INNER, height: tall });
  const best = recap.topEntries
    .slice(0, 5)
    .map((entry) => [entry.title, starsText(entry.ratingHalf)] as const);
  const places = recapPlaces(recap).map(({ name, count }) => [name, count] as const);
  const [left, right] = [580, INNER - 580 - 2 * GAP];
  const beside = MARGIN + left + 2 * GAP;
  const bold = { 'font-weight': 700, fill: paint.foreground };
  const brand = { size: 26, 'font-weight': 800, 'letter-spacing': 6, fill: paint.brand };
  const drawn = [
    tag('title', {}, escapeXml(`${said.title} · ${said.period}`)),
    tag('rect', { width, height, fill: paint.background }),
    tag('rect', { width, height: 14, fill: paint.brand }),
    words('FVOCI', line(64, 36), brand),
    words(said.title, line(118, 84), { size: 60, ...bold }),
    words(said.period, line(206, 48), { size: 32, fill: paint.muted }),
    drawnFigures(recap, said, paint),
    heading(said.months, MARGIN, 464, INNER, paint),
    drawnBars(recap.monthlyCounts, (at) => String(at + 1), 500, paint),
    heading(said.ratings, MARGIN, 716, INNER, paint),
    drawnBars(recap.ratingHistogram, (at) => `${starsNumber(at + 1)}★`, 752, paint),
    best.length === 0 ? '' : heading(said.best, MARGIN, 976, left, paint),
    drawnRows(best, { x: MARGIN, y: 1020, width: left }, 124, paint),
    places.length === 0 ? '' : heading(said.regions, beside, 976, right, paint),
    drawnRows(places, { x: beside, y: 1020, width: right }, 72, paint),
  ];
  const root = {
    xmlns: 'http://www.w3.org/2000/svg',
    role: 'img',
    width: width * scale,
    height: height * scale,
    viewBox: `0 0 ${width} ${height}`,
    'font-family': FONT,
  };
  return `${XML_DECLARATION}\n${tag('svg', root, drawn.filter(Boolean).join('\n'))}\n`;
}

/** The recap as Markdown, to paste into a page or a post; what there is none of left out. */
export function recapMarkdown(recap: CatalogRecap, said: RecapWords): string {
  const average = recap.averageRatingHalf;
  const listed = (name: string, lines: readonly string[]): string[] =>
    lines.length === 0 ? [] : ['', `**${plain(name)}**`, '', ...lines];
  return [
    `# ${plainStart(`${said.title} · ${said.period}`)}`,
    '',
    `- ${said.total}: ${recap.totalCount}`,
    ...(average === null ? [] : [`- ${said.average}: ${starsNumber(average)}★`]),
    `- ${said.placed}: ${recap.placedCount}`,
    `- ${said.photos}: ${recap.photoCount}`,
    ...listed(
      said.best,
      recap.topEntries.map((entry, at) =>
        `${at + 1}. ${plainStart(entry.title)} ${starsText(entry.ratingHalf)}`.trimEnd(),
      ),
    ),
    ...listed(
      said.regions,
      recapPlaces(recap).map(({ name, count }) => `- ${plainStart(name)}: ${count}`),
    ),
    '',
  ].join('\n');
}
