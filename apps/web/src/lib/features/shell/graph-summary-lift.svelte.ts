/**
 * How far the stack of transfers (Transfers.svelte) is lifted on a narrow window to clear
 * the summary at the bottom of Knowledge Graph, which comes, goes and grows on its own.
 */
import { on } from 'svelte/events';

/** The height to clear in pixels, 0 without a summary or while `needed` says no; for a component's start. */
export function graphSummaryLift(needed: () => boolean): { readonly px: number } {
  let px = $state(0);

  $effect(() => {
    if (!needed()) {
      px = 0;
      return;
    }
    let observed: HTMLElement | null = null;
    let resize: ResizeObserver | undefined;
    const measure = (): void => {
      const summary = document.querySelector<HTMLElement>("[data-testid='graph-summary']");
      if (summary !== observed) {
        if (observed) resize?.unobserve(observed);
        observed = summary;
        if (observed) resize?.observe(observed);
      }
      if (!summary) {
        px = 0;
        return;
      }
      const rect = summary.getBoundingClientRect();
      const height = Math.ceil(rect.height || summary.offsetHeight);
      const clearance =
        height > 0 && rect.top > 0 && rect.bottom > 0 && rect.bottom <= window.innerHeight
          ? Math.ceil(window.innerHeight - rect.top)
          : height;
      px = height > 0 ? Math.max(height, clearance) : 0;
    };
    if (typeof ResizeObserver !== 'undefined') resize = new ResizeObserver(measure);
    measure();
    const stopResize = on(window, 'resize', measure);
    const mutations = new MutationObserver(measure);
    mutations.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['data-open', 'data-testid'],
    });
    return () => {
      stopResize();
      mutations.disconnect();
      resize?.disconnect();
      px = 0;
    };
  });

  return {
    get px() {
      return px;
    },
  };
}
