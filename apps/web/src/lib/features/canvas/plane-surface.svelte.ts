/**
 * A surface something of a canvas is painted on: as many dots as the screen has, painted anew
 * in the very frame what it shows changes, in the colors of the theme shown.
 */
import { on as listen } from 'svelte/events';
import { createSubscriber } from 'svelte/reactivity';
import { devicePixelRatio } from 'svelte/reactivity/window';

import type { Viewport } from '$lib/logic/viewport.ts';
import { theme } from '$lib/theme.svelte.js';

import { paintOf, type ScreenPaint } from './tints.ts';

/** What words are painted in: another object once a font of the page has arrived, as they are of other widths then. */
export interface Font {
  readonly family: string;
}

/** Followed by what reads it: a font comes only as words need it, some after they were painted. */
const fontsArrive = createSubscriber((update) => listen(document.fonts, 'loadingdone', update));

export interface Painting {
  readonly width: number;
  readonly height: number;
  readonly view: Viewport;
  readonly paint: (on: CanvasRenderingContext2D, colors: ScreenPaint, font: Font) => void;
}

/** Paints what `read` says, for as long as the surface is there; what `read` reads is followed. */
export function painted(read: () => Painting): (surface: HTMLCanvasElement) => void {
  return (surface) => {
    const on = surface.getContext('2d');
    const { fontFamily: family } = getComputedStyle(surface);
    const font = $derived.by((): Font => {
      fontsArrive();
      return { family };
    });
    // The tokens are not state: the theme that gives them their values is.
    const colors = $derived.by(() => ({ of: theme.resolved, paint: paintOf(surface) }));
    $effect(() => {
      const { width, height, view, paint } = read();
      const dots = devicePixelRatio.current ?? 1;
      const [across, down] = [Math.round(width * dots), Math.round(height * dots)];
      if (!on) return;
      // As it is given its size a surface is made blank, which takes longer than to clear it.
      if (surface.width !== across) surface.width = across;
      if (surface.height !== down) surface.height = down;
      on.setTransform(1, 0, 0, 1, 0, 0);
      on.clearRect(0, 0, across, down);
      const scale = view.zoom * dots;
      on.setTransform(scale, 0, 0, scale, view.x * dots, view.y * dots);
      paint(on, colors.paint, font);
    });
  };
}
