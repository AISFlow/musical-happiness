/**
 * Lazy-loaded dialog chunk loaders for workspace-wide AI Q&A and board AI property autofill.
 * Kept strictly behind dynamic `import()` so neither dialog leaks into pre-auth boot,
 * `WorkspaceShellHost`, `BoardPage`, `WikiPage`, or `FileViewer`.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const workspaceAiDialogChunk = new LazyChunk(() => import('./WorkspaceAiDialog.svelte'));

export const boardAiAutofillDialogChunk = new LazyChunk(
  () => import('./BoardAiAutofillDialog.svelte'),
);
