/**
 * A chart of the insights as an SVG file of its own, which Keynote, Notion,
 * Safari and Figma draw as the page did: every colour, font and stroke the
 * page's style sheet gave a shape (and where its text is anchored) written onto the shape, as plain sRGB hex
 * (a theme's colour in OKLCH, or mixed by `color-mix`, is read back through
 * a canvas of one pixel); a background of the surface it was on; a `<title>`. What only
 * the page needs goes: classes, inline styles, focus, roles, `data-`
 * attributes, and the shapes marked `data-export="skip"` (a focus ring).
 * What the page says beside the chart can go with it (`caption`): written under
 * the drawing, broken into lines of its width, and whole in the `<desc>`.
 * The control characters XML 1.0 has no place for (a label may hold one) are
 * left out of its words, so that the file always parses.
 *
 * `standaloneSvg` takes what reads the styles (`Resolve`), so that it can be
 * tried without a browser; `computedResolve` is the browser's.
 */
import { fileName, saveBlob } from '$lib/save.ts';

import { charactersOf, textWidth } from './insights-chart.ts';

const SVG_NS = 'http://www.w3.org/2000/svg';
const XMLNS_NS = 'http://www.w3.org/2000/xmlns/';

/** The presentation attributes a standalone SVG carries. */
export const PAINTED = [
  'fill',
  'fill-opacity',
  'stroke',
  'stroke-width',
  'stroke-opacity',
  'opacity',
  'font-family',
  'font-size',
  'font-weight',
  'text-anchor',
] as const;

export type Painted = (typeof PAINTED)[number];

/** What an element of the chart is painted with, by attribute. */
export type Resolve = (element: Element) => Partial<Record<Painted, string>>;

/** The characters XML 1.0 allows nowhere: the C0 controls but tab, line feed and return. */
// eslint-disable-next-line no-control-regex -- control characters are what is dropped
const NOT_IN_XML = /[\u0000-\u0008\u000B\u000C\u000E-\u001F]/g;

/** `text` without the characters XML 1.0 allows nowhere. */
export const xmlSafe = (text: string): string => text.replace(NOT_IN_XML, '');

/** Whether an attribute is one the page alone needs. */
function pageOnly(name: string): boolean {
  return (
    name === 'class' ||
    name === 'style' ||
    name === 'tabindex' ||
    name === 'role' ||
    name === 'focusable' ||
    name.startsWith('aria-') ||
    name.startsWith('data-') ||
    name.startsWith('on')
  );
}

/** The width and height the SVG is drawn at: its `viewBox`, else its attributes. */
function sizeOf(svg: Element): { width: string; height: string } {
  const box = (svg.getAttribute('viewBox') ?? '').split(/[\s,]+/).map(Number);
  const [, , width, height] = box;
  if (box.length === 4 && width !== undefined && height !== undefined && width > 0) {
    return { width: String(width), height: String(height) };
  }
  return { width: svg.getAttribute('width') ?? '640', height: svg.getAttribute('height') ?? '360' };
}

/** The height of a line of the caption, and the room between the chart and its first. */
const CAPTION_LINE = 20;
const CAPTION_GAP = 8;

/** `parts` in as few lines no wider than `room` as they fill in turn, `glue` between two on a line. */
function filled(parts: readonly string[], room: number, glue: string): string[] {
  const lines: string[] = [];
  for (const part of parts) {
    const longer = `${lines.at(-1) ?? ''}${glue}${part}`;
    if (lines.length > 0 && textWidth(longer) <= room) lines[lines.length - 1] = longer;
    else lines.push(part);
  }
  return lines;
}

/**
 * `text` in lines no wider than `room`, broken between words; a word wider than a line, as
 * a name written without a space may be, is broken between its characters, none left out.
 */
const wrapped = (text: string, room: number): string[] =>
  filled(text.split(' '), room, ' ').flatMap((line) =>
    textWidth(line) <= room ? [line] : filled(charactersOf(line), room, ''),
  );

/**
 * Writes `lines` under the chart `copy` (drawn `width` by `height`), painted as `paint`,
 * and whole in its description; gives the height with them.
 */
function writeCaption(
  copy: Element,
  lines: readonly string[],
  { width, height }: { width: string; height: string },
  paint: ReturnType<Resolve>,
): string {
  const doc = copy.ownerDocument;
  const top = Number(height) + CAPTION_GAP;
  const drawn = lines.flatMap((line) => wrapped(xmlSafe(line), Number(width)));
  drawn.forEach((line, at) => {
    const text = doc.createElementNS(SVG_NS, 'text');
    for (const [name, value] of Object.entries(paint)) if (value) text.setAttribute(name, value);
    text.setAttribute('text-anchor', 'start');
    text.setAttribute('x', '0');
    text.setAttribute('y', String(top + (at + 0.5) * CAPTION_LINE));
    text.setAttribute('dy', '0.35em');
    text.textContent = line;
    copy.append(text);
  });
  const whole = doc.createElementNS(SVG_NS, 'desc');
  whole.textContent = xmlSafe(lines.join('\n'));
  copy.prepend(whole);
  return String(top + drawn.length * CAPTION_LINE);
}

/**
 * The chart `svg` as the text of a file of its own: titled `title`, on a
 * background of `background`, with every shape painted as `resolve` reads it,
 * and the lines of `caption` under it, where there are any.
 */
export function standaloneSvg(
  svg: SVGSVGElement,
  options: { title: string; background: string; resolve: Resolve; caption?: readonly string[] },
): string {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  const originals = [svg, ...svg.querySelectorAll('*')];
  const copies = [copy, ...copy.querySelectorAll('*')];
  const skipped: Element[] = [];
  originals.forEach((original, at) => {
    const target = copies[at];
    if (!target) return;
    if (original.getAttribute('data-export') === 'skip') skipped.push(target);
    for (const attribute of [...target.attributes]) {
      if (pageOnly(attribute.name)) target.removeAttribute(attribute.name);
    }
    for (const [name, value] of Object.entries(options.resolve(original))) {
      if (value) target.setAttribute(name, value);
    }
  });
  for (const element of skipped) element.remove();
  for (const element of [copy, ...copy.querySelectorAll('*')]) {
    for (const attribute of element.attributes) {
      const safe = xmlSafe(attribute.value);
      if (safe !== attribute.value) attribute.value = safe;
    }
    for (const node of element.childNodes) {
      const words = node.nodeType === node.TEXT_NODE ? (node.nodeValue ?? '') : '';
      if (xmlSafe(words) !== words) node.nodeValue = xmlSafe(words);
    }
  }
  const size = sizeOf(svg);
  const { width } = size;
  const caption = options.caption ?? [];
  const label = svg.querySelector('text') ?? svg;
  const height =
    caption.length === 0 ? size.height : writeCaption(copy, caption, size, options.resolve(label));
  // Declared in its own namespace, the serializer writes it once and adds none of its own.
  copy.setAttributeNS(XMLNS_NS, 'xmlns', SVG_NS);
  copy.setAttribute('width', width);
  copy.setAttribute('height', height);
  if (caption.length > 0 || !copy.getAttribute('viewBox'))
    copy.setAttribute('viewBox', `0 0 ${width} ${height}`);
  const doc = copy.ownerDocument;
  const background = doc.createElementNS(SVG_NS, 'rect');
  background.setAttribute('width', '100%');
  background.setAttribute('height', '100%');
  background.setAttribute('fill', options.background);
  const title = doc.createElementNS(SVG_NS, 'title');
  title.textContent = xmlSafe(options.title);
  for (const old of copy.querySelectorAll(':scope > title')) old.remove();
  copy.prepend(title, background);
  const text = new XMLSerializer().serializeToString(copy);
  return `<?xml version="1.0" encoding="UTF-8"?>\n${text}\n`;
}

/** Two hexadecimal digits of a byte. */
const hex = (byte: number): string => byte.toString(16).padStart(2, '0');

/**
 * Reads any CSS colour as sRGB through a canvas of one pixel: `none` for a
 * transparent one, else `#rrggbb` and its alpha. A colour the canvas cannot
 * read (an empty one, a word it does not know) is `none`: the fill is made
 * transparent before each, as a canvas keeps its last fill where it is given
 * one it cannot read. Without a canvas (a browser that gives none), all are.
 */
export function colorReader(): (color: string) => { color: string; alpha: number } {
  const canvas = document.createElement('canvas');
  canvas.width = 1;
  canvas.height = 1;
  const context = canvas.getContext('2d', { willReadFrequently: true });
  const read = new Map<string, { color: string; alpha: number }>();
  return (color) => {
    const known = read.get(color);
    if (known) return known;
    let found = { color: 'none', alpha: 0 };
    if (context && color.trim() !== '' && color !== 'none' && color !== 'transparent') {
      context.clearRect(0, 0, 1, 1);
      context.fillStyle = 'transparent';
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      const [red = 0, green = 0, blue = 0, alpha = 0] = context.getImageData(0, 0, 1, 1).data;
      if (alpha > 0) found = { color: `#${hex(red)}${hex(green)}${hex(blue)}`, alpha: alpha / 255 };
    }
    read.set(color, found);
    return found;
  };
}

/** A paint and its opacity, as attributes: the colour's own alpha folded into the opacity. */
function paint(
  value: string,
  opacity: string,
  readColor: ReturnType<typeof colorReader>,
): [string, string] {
  if (value === 'none' || value.startsWith('url(')) return ['none', '1'];
  const { color, alpha } = readColor(value);
  const times = Number.parseFloat(opacity);
  return [color, String(Math.round((Number.isFinite(times) ? times : 1) * alpha * 1000) / 1000)];
}

/** What the browser paints each element with, as it has worked it out from the style sheets. */
export function computedResolve(): Resolve {
  const readColor = colorReader();
  return (element) => {
    const style = getComputedStyle(element);
    const [fill, fillOpacity] = paint(style.fill, style.fillOpacity, readColor);
    const [stroke, strokeOpacity] = paint(style.stroke, style.strokeOpacity, readColor);
    const painted: Partial<Record<Painted, string>> = {
      fill,
      'fill-opacity': fillOpacity,
      stroke,
      'stroke-opacity': strokeOpacity,
      opacity: style.opacity,
    };
    if (stroke !== 'none') painted['stroke-width'] = style.strokeWidth;
    if (element.localName === 'text' || element.localName === 'svg') {
      painted['font-family'] = style.fontFamily;
      painted['font-size'] = style.fontSize;
      painted['font-weight'] = style.fontWeight;
      // A label set against the end of its column, or a total in the middle of the donut.
      painted['text-anchor'] = style.textAnchor;
    }
    return painted;
  };
}

/**
 * Saves the chart `svg` as `<name>.svg`, painted as it is shown on `surface`, with `caption`
 * under it; gives the name of the file as it is saved (what no file name may hold left out).
 */
export function saveChartSvg(
  svg: SVGSVGElement,
  title: string,
  name: string,
  surface: Element,
  caption: readonly string[] = [],
): string {
  const { color } = colorReader()(getComputedStyle(surface).backgroundColor);
  const text = standaloneSvg(svg, {
    title,
    background: color === 'none' ? 'white' : color,
    resolve: computedResolve(),
    caption,
  });
  const saved = fileName(name, '.svg', 'chart');
  saveBlob(new Blob([text], { type: 'image/svg+xml;charset=utf-8' }), saved);
  return saved;
}
