/**
 * A canvas as a picture of its own (SVG): its frames, lines, shapes, cards,
 * references and notes, drawn from what they are and not from the screen, in
 * colors given as plain values. It names nothing outside itself: no font, no
 * picture, no style sheet. Every word goes through `escapeXml`.
 */
import { around } from './canvas-arrange.ts';
import {
  CANVAS_COLORS,
  type Box,
  type CanvasColor,
  type CanvasItem,
  type DrawnEdge,
} from './canvas-items.ts';
import { arrowsOf, shapePath, type Curve } from './canvas-paths.ts';
import { escapeXml, XML_DECLARATION } from './xml.ts';

/** The colors of the theme the picture is drawn in, as `#rrggbb`. */
export interface Paint {
  readonly background: string;
  readonly foreground: string;
  readonly muted: string;
  readonly card: string;
  readonly border: string;
  readonly tints: Readonly<Record<CanvasColor, string>>;
  /** The same darker, for lines. */
  readonly inks: Readonly<Record<CanvasColor, string>>;
}

export interface PictureCard {
  readonly box: Box;
  readonly title: string;
  /** What is told of it under its title. */
  readonly notes: string;
}

export interface PictureItem {
  readonly item: CanvasItem;
  readonly color: CanvasColor;
  /** What it says to the reader: a reference, the title they see. */
  readonly words: string;
}

export interface PictureLine {
  readonly curve: Curve;
  /** None for the line of a relation. */
  readonly edge?: DrawnEdge | undefined;
}

export interface Picture {
  readonly title: string;
  readonly cards: readonly PictureCard[];
  readonly items: readonly PictureItem[];
  readonly lines: readonly PictureLine[];
}

/** The room around what is drawn. */
const MARGIN = 40;
const FONT = 'system-ui, -apple-system, "Segoe UI", "Noto Sans", "Noto Sans KR", sans-serif';

type Attributes = Readonly<Record<string, string | number | undefined>>;

/** One element, its attributes and what is in it: `inner` is markup already. */
function tag(name: string, attributes: Attributes, inner = ''): string {
  const written = Object.entries(attributes)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => ` ${key}="${escapeXml(String(value))}"`)
    .join('');
  return inner === '' ? `<${name}${written}/>` : `<${name}${written}>${inner}</${name}>`;
}

/** About how wide a character is, in ems: one of East Asia or an emoji a whole one. */
const widthOf = (char: string): number => ((char.codePointAt(0) ?? 0) >= 0x1100 ? 1 : 0.56);

/** About how wide `text` is in letters of `size`. */
export const widthOfWords = (text: string, size: number): number =>
  Array.from(text, widthOf).reduce((sum, one) => sum + one, 0) * size;

/** `text` in lines of about `width`, `most` at most: the last ends in an ellipsis where more was. */
export function wrapped(text: string, width: number, size: number, most: number): string[] {
  const room = Math.max(1, width / size);
  const lines: string[] = [];
  for (const paragraph of text.split('\n')) {
    let line = '';
    let used = 0;
    for (const word of paragraph.match(/\s+|\S+/gu) ?? []) {
      const long = Array.from(word, widthOf).reduce((sum, one) => sum + one, 0);
      if (used + long > room && line.trim() !== '') {
        lines.push(line.trimEnd());
        [line, used] = ['', 0];
        if (word.trim() === '') continue;
      }
      for (const char of word) {
        // A word longer than a whole line is cut where it does not fit.
        if (used + widthOf(char) > room && line !== '') {
          lines.push(line);
          [line, used] = ['', 0];
        }
        line += char;
        used += widthOf(char);
      }
    }
    lines.push(line.trimEnd());
    if (lines.length > most) break;
  }
  if (lines.length <= most) return lines;
  const kept = lines.slice(0, Math.max(0, most));
  return kept.map((line, index) => (index === kept.length - 1 ? `${line}…` : line));
}

interface TextStyle {
  readonly size: number;
  readonly fill: string;
  readonly weight?: number;
  /** The words around the middle of the box, not from its top left corner. */
  readonly centered?: boolean;
}

/** `text` in `box`, as many lines as it has room for. */
function words(text: string, box: Box, { size, fill, weight, centered }: TextStyle): string {
  const leading = Math.round(size * 1.4);
  const lines = wrapped(text, box.width, size, Math.max(1, Math.floor(box.height / leading)));
  if (lines.every((line) => line === '')) return '';
  const x = centered ? box.x + box.width / 2 : box.x;
  const top = centered ? box.y + (box.height - lines.length * leading) / 2 : box.y;
  const spans = lines.map((line, index) =>
    line === ''
      ? ''
      : tag('tspan', { x, y: Math.round(top + index * leading + size) }, escapeXml(line)),
  );
  const anchor = centered ? 'middle' : undefined;
  return tag(
    'text',
    { 'font-size': size, 'font-weight': weight, fill, 'text-anchor': anchor },
    spans.join(''),
  );
}

const inset = ({ x, y, width, height }: Box, by: number): Box => ({
  x: x + by,
  y: y + by,
  width: Math.max(1, width - 2 * by),
  height: Math.max(1, height - 2 * by),
});

const rect = ({ x, y, width, height }: Box, attributes: Attributes) =>
  tag('rect', { x, y, width, height, ...attributes });

function drawnItem({ item, color, words: said }: PictureItem, paint: Paint): string {
  const tint = paint.tints[color];
  const outline = { stroke: paint.muted, 'stroke-width': 1 };
  const plain = { size: 14, fill: paint.foreground };
  switch (item.kind) {
    case 'frame':
      return (
        rect(item, { rx: 10, fill: tint, 'fill-opacity': 0.3, ...outline }) +
        words(said, { ...inset(item, 12), height: 22 }, { ...plain, size: 16, weight: 600 })
      );
    case 'sticky':
      return rect(item, { rx: 4, fill: tint }) + words(said, inset(item, 12), plain);
    case 'shape': {
      const d = shapePath(item.shape, item.width, item.height);
      const at = `translate(${item.x} ${item.y})`;
      const room = inset(item, Math.min(item.width, item.height) * 0.16);
      return (
        tag('path', { d, transform: at, fill: tint, ...outline }) +
        words(said, room, { ...plain, centered: true })
      );
    }
    case 'reference':
      return (
        rect(item, { rx: 8, fill: paint.card, stroke: paint.border }) +
        words(said, inset(item, 14), { ...plain, weight: 600 })
      );
  }
}

function drawnCard({ box, title, notes }: PictureCard, paint: Paint): string {
  const { x, y, width, height } = inset(box, 10);
  return (
    rect(box, { rx: 8, fill: paint.card, stroke: paint.border }) +
    words(title, { x, y, width, height: 36 }, { size: 13, fill: paint.foreground, weight: 500 }) +
    words(notes, { x, y: y + height - 16, width, height: 16 }, { size: 11, fill: paint.muted })
  );
}

function drawnLine({ curve, edge }: PictureLine, paint: Paint): string {
  const heads = edge ? arrowsOf(edge) : { start: false, end: true };
  const label = edge?.label;
  const head = `url(#${headId(edge?.color)})`;
  const line = tag('path', {
    d: curve.path,
    fill: 'none',
    stroke: edge?.color ? paint.inks[edge.color] : paint.muted,
    'stroke-width': edge ? 2 : 1.25,
    'stroke-dasharray': !edge || edge.dashed ? '6 5' : undefined,
    'marker-start': heads.start ? head : undefined,
    'marker-end': heads.end ? head : undefined,
  });
  if (!label) return line;
  const { x, y } = curve.middle;
  const [text = ''] = wrapped(label, 220, 13, 1);
  const width = widthOfWords(text, 13) + 13;
  const box = { x: x - width / 2, y: y - 11, width, height: 22 };
  const style = { size: 13, fill: paint.foreground, centered: true };
  return line + rect(box, { rx: 6, fill: paint.background }) + words(text, box, style);
}

const headId = (color?: CanvasColor) => `head-${color ?? 'plain'}`;

/** The head an arrow ends in, which a line of its color names. */
function drawnHead(id: string, fill: string): string {
  const box = { viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 14, markerHeight: 14 };
  return tag(
    'marker',
    { id, ...box, markerUnits: 'userSpaceOnUse', orient: 'auto-start-reverse' },
    tag('path', { d: 'M0 0 L10 5 L0 10 z', fill }),
  );
}

/** Twice as large as the plane has it, where a picture made of dots may be. */
const RASTER_SCALE = 2;
/** The longest side and the most dots of a picture that every browser draws: iOS draws no more. */
const RASTER_SIDE_MAX = 8192;
const RASTER_AREA_MAX = 16_777_216;

interface Size {
  readonly width: number;
  readonly height: number;
}

/** How many dots a picture of `width` by `height` is made of. */
export function rasterOf({ width, height }: Size): Size {
  const scale = Math.min(
    RASTER_SCALE,
    RASTER_SIDE_MAX / Math.max(width, height),
    Math.sqrt(RASTER_AREA_MAX / (width * height)),
  );
  const dots = (side: number) => Math.max(1, Math.floor(side * scale));
  return { width: dots(width), height: dots(height) };
}

/**
 * The picture, and how large it is: as large as what it shows, or as `sized` makes of that, all
 * of it shown still.
 */
export function canvasSvg(
  picture: Picture,
  paint: Paint,
  sized: (whole: Size) => Size = (whole) => whole,
): Size & { svg: string } {
  const boxes = [...picture.cards.map(({ box }) => box), ...picture.items.map(({ item }) => item)];
  const all = inset(around(boxes) ?? { x: 0, y: 0, width: 320, height: 200 }, -MARGIN);
  const { width, height } = all;
  const size = sized({ width, height });
  const frames = picture.items.filter(({ item }) => item.kind === 'frame');
  const notes = picture.items.filter(({ item }) => item.kind === 'sticky');
  const others = picture.items.filter(
    ({ item }) => item.kind === 'shape' || item.kind === 'reference',
  );
  const heads = [
    drawnHead(headId(), paint.muted),
    ...CANVAS_COLORS.map((color) => drawnHead(headId(color), paint.inks[color])),
  ];
  const drawn = [
    tag('title', {}, escapeXml(picture.title)),
    tag('defs', {}, heads.join('')),
    rect(all, { fill: paint.background }),
    ...frames.map((one) => drawnItem(one, paint)),
    ...picture.lines.map((one) => drawnLine(one, paint)),
    ...picture.cards.map((one) => drawnCard(one, paint)),
    ...[...others, ...notes].map((one) => drawnItem(one, paint)),
  ];
  const root = {
    xmlns: 'http://www.w3.org/2000/svg',
    ...size,
    viewBox: `${all.x} ${all.y} ${width} ${height}`,
    'font-family': FONT,
  };
  return { svg: `${XML_DECLARATION}\n${tag('svg', root, drawn.join('\n'))}\n`, ...size };
}
