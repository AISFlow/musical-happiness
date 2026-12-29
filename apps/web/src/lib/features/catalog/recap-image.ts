/**
 * What the poster of a recap needs of the browser: the colors of the theme shown, and a PNG
 * made of the SVG. Both stay in the page; nothing is asked of a server.
 */
import type { PosterPaint } from './recap-poster.ts';

/** A color every browser knows by name, and what is read back of it: no two parts are alike. */
const KNOWN = { name: 'tomato', dot: [255, 99, 71] };

/** The red, green and blue of `colors` painted one over the other. */
function dotOf(context: CanvasRenderingContext2D, ...colors: string[]): number[] {
  for (const color of colors) {
    context.fillStyle = color;
    context.fillRect(0, 0, 1, 1);
  }
  return Array.from(context.getImageData(0, 0, 1, 1).data.slice(0, 3));
}

/**
 * The colors of the theme as `#rrggbb`: a token may be of any color space, which a picture
 * opened elsewhere may not know, so each is painted once and read back. A browser that gives
 * no surface to paint on, or that tells other dots than were painted to keep a reader from
 * being known by them, leaves them as the theme writes them, which other browsers read.
 */
export function posterPaint(root: Element): PosterPaint {
  const surface = document.createElement('canvas');
  [surface.width, surface.height] = [1, 1];
  const context = surface.getContext('2d', { willReadFrequently: true });
  const isTrue = context !== null && dotOf(context, KNOWN.name).join() === KNOWN.dot.join();
  const style = getComputedStyle(root);
  const read = (token: string): string => {
    const written = style.getPropertyValue(token).trim();
    if (!context || !isTrue) return written || 'currentColor';
    // Over the page: a token of the dark theme may let it through.
    const dot = dotOf(context, style.getPropertyValue('--background'), written);
    return `#${dot.map((part) => part.toString(16).padStart(2, '0')).join('')}`;
  };
  return {
    background: read('--background'),
    foreground: read('--foreground'),
    muted: read('--muted-foreground'),
    tile: read('--muted'),
    bar: read('--chart-3'),
    brand: read('--primary'),
  };
}

export const svgFile = (svg: string): Blob =>
  new Blob([svg], { type: 'image/svg+xml;charset=utf-8' });

/** `svg` as a PNG of `width` by `height`; rejects where the browser makes no picture of it. */
export async function pngFile(svg: string, width: number, height: number): Promise<Blob> {
  const address = URL.createObjectURL(svgFile(svg));
  try {
    const image = new Image();
    image.src = address;
    await image.decode();
    const surface = document.createElement('canvas');
    [surface.width, surface.height] = [width, height];
    const drawn = surface.getContext('2d');
    if (!drawn) throw new Error('the browser has no surface to draw the recap on');
    drawn.drawImage(image, 0, 0, width, height);
    const png = await new Promise<Blob | null>((resolve) => {
      surface.toBlob(resolve, 'image/png');
    });
    if (!png) throw new Error('the browser made no PNG of the recap');
    return png;
  } finally {
    URL.revokeObjectURL(address);
  }
}
