/**
 * A canvas saved as a picture: what its reader sees of it, drawn anew
 * (logic/canvas-svg.ts) in the colors the theme has now, as an SVG or, at
 * twice its size where that is not too large, a PNG. All of it is made in the
 * browser, of the papers its reader may see at that moment.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { CANVAS_COLORS, type CanvasColor } from '$lib/logic/canvas-items.ts';
import type { Paint, Picture } from '$lib/logic/canvas-svg.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

import type { CanvasContext } from './canvas-context.ts';
import { cardParts } from './card-parts.ts';
import { cardBox } from './canvas.ts';
import { colorOfItem, tintToken } from './tints.ts';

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

/** The canvas as its reader sees it: a reference by the title they may read. */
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
          return { item, color, words: seen || m.canvas_reference_unseen() };
        }
      }
    }),
    lines: edges.flatMap(({ data }) => (data ? [{ curve: data.curve, edge: data.edge }] : [])),
  };
}

const svgBlob = (svg: string) => new Blob([svg], { type: 'image/svg+xml' });

async function drawing(context: CanvasContext, isRaster: boolean) {
  const { canvasSvg, rasterOf } = await import('$lib/logic/canvas-svg.ts');
  await context.papers.refresh();
  const paint = paintOf(document.documentElement);
  return canvasSvg(pictureOf(context), paint, isRaster ? rasterOf : undefined);
}

export async function svgOf(context: CanvasContext): Promise<Blob> {
  return svgBlob((await drawing(context, false)).svg);
}

export async function pngOf(context: CanvasContext): Promise<Blob> {
  // As large as the PNG from the start: the browser makes dots of all of it as it reads it.
  const { svg, width, height } = await drawing(context, true);
  const address = URL.createObjectURL(svgBlob(svg));
  try {
    const image = new Image();
    image.src = address;
    await image.decode();
    const surface = document.createElement('canvas');
    [surface.width, surface.height] = [width, height];
    const drawn = surface.getContext('2d');
    if (!drawn) throw new Error('the browser has no surface to draw the canvas on');
    drawn.drawImage(image, 0, 0, width, height);
    const png = await new Promise<Blob | null>((resolve) => {
      surface.toBlob(resolve, 'image/png');
    });
    if (!png) throw new Error('the browser made no PNG of the canvas');
    return png;
  } finally {
    URL.revokeObjectURL(address);
  }
}
