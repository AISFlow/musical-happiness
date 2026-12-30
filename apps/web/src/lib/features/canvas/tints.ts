/** The colors of what lies on a canvas: tokens of the theme (styles/app.css), and their names. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { CANVAS_COLORS, type CanvasColor, type CanvasItem } from '$lib/logic/canvas-items.ts';
import type { Paint } from '$lib/logic/canvas-svg.ts';
import { PROPERTY_COLORS, type PropertyColor } from '$lib/logic/wire.ts';

const TOKENS: Record<CanvasColor, string> = {
  amber: '--option-yellow',
  blue: '--option-blue',
  green: '--option-green',
  pink: '--option-pink',
  purple: '--option-purple',
  neutral: '--option-gray',
};

const NAMES: Record<CanvasColor, () => string> = {
  amber: m.canvas_color_amber,
  blue: m.property_color_blue,
  green: m.property_color_green,
  pink: m.property_color_pink,
  purple: m.property_color_purple,
  neutral: m.canvas_color_neutral,
};

export function tintToken(color: CanvasColor): string {
  return TOKENS[color];
}

export function tintName(color: CanvasColor): string {
  return NAMES[color]();
}

/** The color an item is drawn in: a note without one is amber, everything else neutral. */
export function colorOfItem(item: CanvasItem): CanvasColor {
  if (item.kind === 'reference') return 'neutral';
  return item.color ?? (item.kind === 'sticky' ? 'amber' : 'neutral');
}

/** The style of an element's tint, as its parts read it (`var(--tint)`). */
export function tintStyle(color: CanvasColor): string {
  return `--tint: var(${TOKENS[color]})`;
}

function ofEach<Color extends string>(
  colors: readonly Color[],
  give: (color: Color) => string,
): Record<Color, string> {
  return Object.fromEntries(colors.map((color) => [color, give(color)])) as Record<Color, string>;
}

/** The colors a canvas is painted in on the screen: besides, those of what cards show. */
export interface ScreenPaint extends Paint {
  /** The outline of what is selected. */
  readonly chosen: string;
  /** The edge of a reference. */
  readonly ring: string;
  readonly options: Readonly<Record<PropertyColor, string>>;
}

/**
 * The colors of the theme as `#rrggbb`: a token may be of any color space, which a picture
 * opened elsewhere may not know, so each is painted once and read back.
 */
export function paintOf(root: Element): ScreenPaint {
  const surface = document.createElement('canvas');
  [surface.width, surface.height] = [1, 1];
  const context = surface.getContext('2d', { willReadFrequently: true });
  const style = getComputedStyle(root);
  const paint = (token: string, alpha = 1): void => {
    if (!context) return;
    context.globalAlpha = alpha;
    context.fillStyle = style.getPropertyValue(token);
    context.fillRect(0, 0, 1, 1);
  };
  /** The color of `token`, with so much of the text's color over it as `ink`. */
  const read = (token: string, ink = 0): string => {
    if (!context) return 'currentColor';
    paint('--background');
    paint(token);
    paint('--foreground', ink);
    const [r = 0, g = 0, b = 0] = context.getImageData(0, 0, 1, 1).data;
    return `#${[r, g, b].map((part) => part.toString(16).padStart(2, '0')).join('')}`;
  };
  return {
    background: read('--background'),
    foreground: read('--foreground'),
    muted: read('--muted-foreground'),
    card: read('--card'),
    border: read('--border'),
    chosen: read('--primary'),
    ring: read('--ring'),
    tints: ofEach(CANVAS_COLORS, (color) => read(tintToken(color))),
    inks: ofEach(CANVAS_COLORS, (color) => read(tintToken(color), 0.3)),
    options: ofEach(PROPERTY_COLORS, (color) => read(`--option-${color}`)),
  };
}
