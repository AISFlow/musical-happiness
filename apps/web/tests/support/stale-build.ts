import { staleBuild } from '$lib/chunk-reload.svelte.ts';

/**
 * Puts `chunk-reload.svelte.ts` back as a page that just loaded: no newer
 * build known, not leaving, and (unless `keepReloaded`, a page that came back
 * from loading anew) no version it was loaded anew for.
 */
export function resetStaleBuild(options: { keepReloaded?: boolean } = {}): void {
  staleBuild.detected = false;
  staleBuild.live = undefined;
  window.dispatchEvent(new Event('pageshow'));
  if (!options.keepReloaded) sessionStorage.removeItem('fvoci:reloaded-for');
}
