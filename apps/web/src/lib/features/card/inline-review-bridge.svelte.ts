/**
 * Lazy bridge state connecting `CardBody.svelte` to the on-demand
 * `InlineReviewHost.svelte` chunk without importing any review UI statically.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';
import type { InlineCommentSelection } from '$lib/editor/body-editor.ts';
import type { EditorReviewMode } from '$lib/editor/suggestion-marks.ts';

export const inlineReviewChunk = new LazyChunk(
  () => import('./inline-review/InlineReviewHost.svelte'),
);

export class InlineReviewBridge {
  mode = $state<EditorReviewMode>('edit');
  editorTick = $state(0);
  pendingSelection = $state<InlineCommentSelection | undefined>(undefined);
  clickedThread = $state<{ id: string; seq: number } | undefined>(undefined);
  clickedSuggestion = $state<{ id: string; rect: DOMRect; seq: number } | undefined>(undefined);
  layout = $state({ docked: false, overlayOpen: false });
  #seq = 0;

  syncEnabled(enabled: boolean): void {
    if (enabled) {
      inlineReviewChunk.ensure();
    } else {
      this.layout = { docked: false, overlayOpen: false };
      this.mode = 'edit';
      this.pendingSelection = undefined;
    }
  }

  bumpEditor(): void {
    this.editorTick += 1;
  }

  requestComment(selection: InlineCommentSelection): void {
    this.pendingSelection = selection;
  }

  clearPending(): void {
    this.pendingSelection = undefined;
  }

  openThread(id: string): void {
    this.clickedThread = { id, seq: ++this.#seq };
  }

  openSuggestion(id: string, anchor: HTMLElement): void {
    this.clickedSuggestion = { id, rect: anchor.getBoundingClientRect(), seq: ++this.#seq };
  }
}
