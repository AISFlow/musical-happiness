/** What shows a wiki's page as slides, fetched when a reader first presents one. */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const wikiSlidesChunk = new LazyChunk(
  () => import('$lib/features/wiki-slides/WikiSlidesModal.svelte'),
);
