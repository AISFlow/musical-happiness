/**
 * Lazy-loaded dialog chunk loaders for workspace-wide AI Q&A, board AI property autofill,
 * and the drafts of action items and flashcards. Kept strictly behind dynamic `import()`
 * so no dialog leaks into pre-auth boot, `WorkspaceShellHost`, `BoardPage`, `WikiPage`, or
 * `FileViewer`.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const workspaceAiDialogChunk = new LazyChunk(() => import('./WorkspaceAiDialog.svelte'));

export const boardAiAutofillDialogChunk = new LazyChunk(
  () => import('./BoardAiAutofillDialog.svelte'),
);

export const actionItemsDialogChunk = new LazyChunk(() => import('./ActionItemsDialog.svelte'));

export const flashcardDraftsDialogChunk = new LazyChunk(
  () => import('./FlashcardDraftsDialog.svelte'),
);
