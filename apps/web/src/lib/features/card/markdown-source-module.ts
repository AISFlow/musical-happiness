/**
 * The module that turns a body into Markdown and back (`markdown-source.ts`), for
 * MarkdownSourceEditor.svelte: fetched once, when the reader first turns to the source or
 * is about to.
 */
import type * as MarkdownSource from '$lib/editor/markdown-source.ts';

export type MarkdownSourceModule = typeof MarkdownSource;

let loaded: MarkdownSourceModule | undefined;
let inflight: Promise<MarkdownSourceModule> | undefined;

/** The module, once it was fetched. */
export const loadedMarkdownSource = (): MarkdownSourceModule | undefined => loaded;

export function fetchMarkdownSource(): Promise<MarkdownSourceModule> {
  if (loaded) return Promise.resolve(loaded);
  inflight ??= import('$lib/editor/markdown-source.ts')
    .then((mod) => (loaded = mod))
    .finally(() => {
      inflight = undefined;
    });
  return inflight;
}

/** Fetches it ahead; whether that was of use. A failure is not said: the press fetches it again. */
export async function prefetchMarkdownSource(): Promise<boolean> {
  if (loaded || inflight) return true;
  try {
    await fetchMarkdownSource();
    return true;
  } catch {
    return false;
  }
}
