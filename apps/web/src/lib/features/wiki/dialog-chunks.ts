/**
 * Shared `LazyChunk` singletons for rarely opened wiki/course dialogs
 * (`MovePageDialog`, `WikiSettingsDialog`), loaded on first open so `WikiPage`,
 * `CoursePage`, and `JournalPage` keep their initial chunks lean.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const movePageDialogChunk = new LazyChunk(() => import('./MovePageDialog.svelte'));
export const wikiSettingsDialogChunk = new LazyChunk(() => import('./WikiSettingsDialog.svelte'));
export const importDocumentDialogChunk = new LazyChunk(
  () => import('./ImportDocumentDialog.svelte'),
);
