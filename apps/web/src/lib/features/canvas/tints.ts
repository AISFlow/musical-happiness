/** The colors of what lies on a canvas: tokens of the theme (styles/app.css), and their names. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CanvasColor, CanvasItem } from '$lib/logic/canvas-items.ts';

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

/** The color of an element on the map: a card's where it is no item. */
export function mapColor(item: CanvasItem | undefined): string {
  if (!item) return 'var(--muted-foreground)';
  const color = `var(${tintToken(colorOfItem(item))})`;
  // What a frame holds is seen through it.
  return item.kind === 'frame' ? `color-mix(in oklab, ${color} 45%, transparent)` : color;
}
