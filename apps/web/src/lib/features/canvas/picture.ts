/**
 * A canvas saved as a picture: what its reader sees of it, drawn anew
 * (logic/canvas-svg.ts) in the colors the theme has now, as an SVG or, at
 * twice its size, a PNG. All of it is made in the browser.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { CANVAS_COLORS, type CanvasColor } from '$lib/logic/canvas-items.ts';
import type { Paint, Picture } from '$lib/logic/canvas-svg.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

import type { CanvasContext } from './canvas-context.ts';
import { cardParts } from './card-parts.ts';
import { cardBox } from './canvas.ts';
import { colorOfItem, tintToken } from './tints.ts';

/** The longest side of a PNG: a browser draws nothing on a larger one. */
const PNG_SIDE_MAX = 8192;
const PNG_SCALE = 2;

function ofEach(give: (color: CanvasColor) => string): Record<CanvasColor, string> {
  return Object.fromEntries(CANVAS_COLORS.map((color) => [color, give(color)])) as Record<
    CanvasColor,
    string
  >;
}

/**
 * The colors of the theme as `#rrggbb`: a token may be of any color space, which a picture
 * opened elsewhere may not know, so each is painted once and read back.
 */
function paintOf(root: Element): Paint {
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
    tints: ofEach((color) => read(tintToken(color))),
    inks: ofEach((color) => read(tintToken(color), 0.3)),
  };
}

/** The canvas as its reader sees it: a reference by the title they may read, or its caption. */
function pictureOf({ board, view, whiteboard, papers }: CanvasContext): Picture {
  const { canvas, slides, edges } = whiteboard;
  const titles = referenceTitles(board.workspace);
  const slide = new Map(slides.map(([id], index) => [id, index + 1]));
  return {
    title: view.title,
    cards: board.cards.flatMap((card) => {
      const at = canvas.laid.get(card.id);
      if (!at) return [];
      const { chips } = cardParts(card, board, view.fields.shownProperties);
      const icon = card.fields.icon ? `${card.fields.icon} ` : '';
      const title = icon + (card.title || m['KanbanCard.untitled']());
      return [{ box: cardBox(at), title, notes: chips.map(({ name }) => name).join(' · ') }];
    }),
    items: Object.entries(canvas.items).map(([id, item]) => {
      const color = colorOfItem(item);
      switch (item.kind) {
        case 'sticky':
          return { item, color, words: item.text };
        case 'frame':
          return { item, color, words: `#${String(slide.get(id) ?? 0)} ${item.title}` };
        case 'shape':
          return { item, color, words: item.label };
        case 'reference': {
          const page = item.targetKind === 'wiki' ? titles.of(item.targetId) : undefined;
          const seen =
            item.targetKind === 'paper'
              ? papers.of(item.targetId)?.title
              : page?.kind === 'page' && page.title;
          return { item, color, words: item.title ?? (seen || m.canvas_reference_unseen()) };
        }
      }
    }),
    lines: edges.flatMap(({ data }) => (data ? [{ curve: data.curve, edge: data.edge }] : [])),
  };
}

const svgBlob = (svg: string) => new Blob([svg], { type: 'image/svg+xml' });

async function drawing(context: CanvasContext) {
  const { canvasSvg } = await import('$lib/logic/canvas-svg.ts');
  return canvasSvg(pictureOf(context), paintOf(document.documentElement));
}

export async function svgOf(context: CanvasContext): Promise<Blob> {
  return svgBlob((await drawing(context)).svg);
}

export async function pngOf(context: CanvasContext): Promise<Blob> {
  const { svg, width, height } = await drawing(context);
  const scale = Math.min(PNG_SCALE, PNG_SIDE_MAX / Math.max(width, height));
  const address = URL.createObjectURL(svgBlob(svg));
  try {
    const image = new Image();
    image.src = address;
    await image.decode();
    const surface = document.createElement('canvas');
    surface.width = Math.max(1, Math.round(width * scale));
    surface.height = Math.max(1, Math.round(height * scale));
    surface.getContext('2d')?.drawImage(image, 0, 0, surface.width, surface.height);
    const png = await new Promise<Blob | null>((resolve) => {
      surface.toBlob(resolve, 'image/png');
    });
    if (!png) throw new Error('the browser made no PNG of the canvas');
    return png;
  } finally {
    URL.revokeObjectURL(address);
  }
}
