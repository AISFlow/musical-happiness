/**
 * A chart of the insights as an SVG file of its own, which Keynote, Notion,
 * Safari and Figma draw as the page did: every colour, font and stroke the
 * page's style sheet gave a shape (and where its text is anchored) written onto the shape, as plain sRGB hex
 * (a theme's colour in OKLCH, or mixed by `color-mix`, is read back through
 * a canvas of one pixel); a background of the surface it was on; a `<title>`. What only
 * the page needs goes: classes, inline styles, focus, roles, `data-`
 * attributes, and the shapes marked `data-export="skip"` (a focus ring).
 *
 * `standaloneSvg` takes what reads the styles (`Resolve`), so that it can be
 * tried without a browser; `computedResolve` is the browser's.
 */
import { fileName, saveBlob } from '$lib/save.ts';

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

/**
 * The chart `svg` as the text of a file of its own: titled `title`, on a
 * background of `background`, with every shape painted as `resolve` reads it.
 */
export function standaloneSvg(
  svg: SVGSVGElement,
  options: { title: string; background: string; resolve: Resolve },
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
  const { width, height } = sizeOf(svg);
  // Declared in its own namespace, the serializer writes it once and adds none of its own.
  copy.setAttributeNS(XMLNS_NS, 'xmlns', SVG_NS);
  copy.setAttribute('width', width);
  copy.setAttribute('height', height);
  if (!copy.getAttribute('viewBox')) copy.setAttribute('viewBox', `0 0 ${width} ${height}`);
  const doc = copy.ownerDocument;
  const background = doc.createElementNS(SVG_NS, 'rect');
  background.setAttribute('width', '100%');
  background.setAttribute('height', '100%');
  background.setAttribute('fill', options.background);
  const title = doc.createElementNS(SVG_NS, 'title');
  title.textContent = options.title;
  for (const old of copy.querySelectorAll(':scope > title')) old.remove();
  copy.prepend(title, background);
  const text = new XMLSerializer().serializeToString(copy);
  return `<?xml version="1.0" encoding="UTF-8"?>\n${text}\n`;
}

/** Two hexadecimal digits of a byte. */
const hex = (byte: number): string => byte.toString(16).padStart(2, '0');

/**
 * Reads any CSS colour as sRGB through a canvas of one pixel: `none` for a
 * transparent one, else `#rrggbb` and its alpha.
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
    if (context && color !== 'none' && color !== 'transparent') {
      context.clearRect(0, 0, 1, 1);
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

/** Saves the chart `svg` as `<name>.svg`, painted as it is shown on `surface`. */
export function saveChartSvg(
  svg: SVGSVGElement,
  title: string,
  name: string,
  surface: Element,
): void {
  const { color } = colorReader()(getComputedStyle(surface).backgroundColor);
  const text = standaloneSvg(svg, {
    title,
    background: color === 'none' ? 'white' : color,
    resolve: computedResolve(),
  });
  saveBlob(
    new Blob([text], { type: 'image/svg+xml;charset=utf-8' }),
    fileName(name, '.svg', 'chart'),
  );
}
