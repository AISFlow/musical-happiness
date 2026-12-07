/**
 * Shared `LazyChunk` singleton for `WikiRevisionsDialog.svelte`, keeping wiki
 * line-by-line diffing and ELN SHA-256 revision sealing strictly out of
 * `WikiPage`'s entry chunk (`<= +0 B` entry bundle impact).
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const wikiRevisionsDialogChunk = new LazyChunk(
  () => import('$lib/features/card/wiki-revisions/WikiRevisionsDialog.svelte'),
);
