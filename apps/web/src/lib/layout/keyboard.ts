/**
 * The on-screen keyboard, where the browser does not make room for it.
 *
 * index.html asks the browser to shrink the page when the keyboard comes up
 * (`interactive-widget=resizes-content`). A browser that does not do that
 * lays the keyboard over the bottom of the page instead, and tells of it only
 * through `visualViewport`. This keeps the height that is covered in the
 * `--keyboard` variable of the root element; sheets, the comment field of a
 * card and anything else pinned to the bottom edge lift themselves by it.
 * Where the page was shrunk the variable stays at 0.
 */

/** The subset of `VisualViewport` geometry needed to track keyboard coverage and pan. */
export interface VisualViewportMetrics {
  height: number;
  offsetTop: number;
  scale: number;
}

/** The visible visual viewport slice inside the layout viewport when unzoomed. */
export interface VisualViewportBounds {
  top: number;
  height: number;
}

/** The height the keyboard covers, from what the window and the visual viewport report. */
export function coveredHeight(layoutHeight: number, visual: VisualViewportMetrics): number {
  // Zoomed in, the visual viewport is smaller for another reason.
  if (visual.scale > 1.01) return 0;
  const covered = layoutHeight - visual.height - visual.offsetTop;
  // A few pixels are rounding, or a toolbar on its way out.
  return covered > 48 ? Math.round(covered) : 0;
}

/**
 * The visible viewport frame (`--visual-top` / `--visual-height`) when the
 * browser is unzoomed and either the keyboard covers the bottom or iOS Safari
 * has panned the visual viewport (`offsetTop > 0`).
 */
export function visualViewportBounds(
  layoutHeight: number,
  visual: VisualViewportMetrics,
): VisualViewportBounds | undefined {
  if (visual.scale > 1.01) return undefined;
  if (coveredHeight(layoutHeight, visual) === 0 && visual.offsetTop <= 0) return undefined;
  return {
    top: Math.max(0, Math.round(visual.offsetTop)),
    height: Math.max(0, Math.round(visual.height)),
  };
}

/**
 * Starts keeping `--keyboard`, `--visual-top`, and `--visual-height` up to
 * date, and tells `onChange` the covered height in pixels whenever it changes.
 * Returns the function that stops.
 */
export function watchKeyboard(onChange?: (height: number) => void): () => void {
  const viewport = window.visualViewport;
  if (!viewport) return () => undefined;
  const root = document.documentElement;
  let last = -1;
  let lastTop: number | undefined = -1;
  let lastHeight: number | undefined = -1;
  const update = (): void => {
    const height = coveredHeight(window.innerHeight, viewport);
    const bounds = visualViewportBounds(window.innerHeight, viewport);
    if (height !== last) {
      last = height;
      root.style.setProperty('--keyboard', `${height}px`);
      onChange?.(height);
    }
    if (bounds?.top !== lastTop || bounds?.height !== lastHeight) {
      lastTop = bounds?.top;
      lastHeight = bounds?.height;
      if (bounds) {
        root.style.setProperty('--visual-top', `${bounds.top}px`);
        root.style.setProperty('--visual-height', `${bounds.height}px`);
      } else {
        root.style.removeProperty('--visual-top');
        root.style.removeProperty('--visual-height');
      }
    }
  };
  update();
  viewport.addEventListener('resize', update);
  viewport.addEventListener('scroll', update);
  return () => {
    viewport.removeEventListener('resize', update);
    viewport.removeEventListener('scroll', update);
    root.style.removeProperty('--keyboard');
    root.style.removeProperty('--visual-top');
    root.style.removeProperty('--visual-height');
  };
}
