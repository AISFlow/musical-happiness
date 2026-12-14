/**
 * Lazy bridge state connecting `CardBody.svelte` to the on-demand
 * `InlineReviewHost.svelte` chunk without importing any review UI statically.
 */
import type { Editor as TiptapEditor } from '@tiptap/core';
import type { Mappable } from '@tiptap/pm/transform';
import type { Snippet } from 'svelte';

import { LazyChunk } from '$lib/chunk-reload.svelte.ts';
import type { InlineCommentSelection } from '$lib/editor/body-editor.ts';
import type { EditorReviewMode } from '$lib/editor/suggestion-marks.ts';
import type { ChangeListener } from '$lib/state/changes.ts';
import type { InlineCommentsApi } from '$lib/state/inline-comments-types.ts';
import { suggestingIn } from '$lib/state/suggesting.svelte.ts';

/** Enclosing review bar host that mounts sibling editor mode controls on the same row. */
export interface FooterHost {
  readonly active: boolean;
  mount(controls: Snippet): () => void;
}

/** What the review of a body (`InlineReviewHost.svelte`) is given, but the bridge. */
export interface ReviewHostProps {
  workspaceId: string;
  blockId: string;
  loadApi: () => Promise<InlineCommentsApi>;
  editor: TiptapEditor | undefined;
  of: 'card' | 'page' | 'unit';
  canEdit: boolean;
  canComment: boolean;
  canAdmin: boolean;
  currentUserId: string | undefined;
  resolveUser: (userId: string) => string;
  /** Listens to the changes of the block's container (`inlineThreadsChanged` among them). */
  watch: ((listener: ChangeListener) => () => void) | undefined;
}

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

  /**
   * Puts `blockId` in `suggestingIn` while this body is suggested in; what it returns takes
   * it out (run as an effect, whose cleanup it is).
   */
  showSuggesting(blockId: string | undefined): (() => void) | undefined {
    if (blockId === undefined || this.mode !== 'suggest') return undefined;
    suggestingIn.add(blockId);
    return () => {
      suggestingIn.delete(blockId);
    };
  }

  bumpEditor(): void {
    this.editorTick += 1;
  }

  requestComment(selection: InlineCommentSelection): void {
    this.pendingSelection = selection;
  }

  /**
   * Follows what was chosen for a comment through a change of the document (typed here,
   * or by another editor) while the comment is being written: it is anchored where the
   * text it quotes is then.
   */
  follow(mapping: Mappable): void {
    const picked = this.pendingSelection;
    if (!picked) return;
    // In place: what shows the quote, and the field being written in, stay as they are.
    picked.from = mapping.map(picked.from, 1);
    picked.to = Math.max(picked.from, mapping.map(picked.to, -1));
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

  /**
   * What the editor of a body tells the review: nothing while the body is not reviewed,
   * and a range chosen for a comment only by who may comment.
   */
  editorHooks(enabled: boolean, canComment: boolean) {
    return {
      onRequestInlineComment:
        enabled && canComment
          ? (picked: InlineCommentSelection) => {
              this.requestComment(picked);
            }
          : undefined,
      onClickInlineThread: enabled
        ? (id: string) => {
            this.openThread(id);
          }
        : undefined,
      onClickSuggestion: enabled
        ? (id: string, anchor: HTMLElement) => {
            this.openSuggestion(id, anchor);
          }
        : undefined,
    };
  }
}
