/**
 * The body the AI assistant is asked about on the page of a card, a wiki page, a course
 * unit or a journal entry: its editor, once its room's editor is made, which a suggestion
 * is put in through and what the reader picked is read from; and where the drafts drawn up
 * from it go. Not reactive on purpose: it is looked at when the reader asks.
 */
import type { Editor as TiptapEditor } from '@tiptap/core';

import type { AiDraftPlaces, DraftDestination } from '$lib/features/ai/draft-rows.svelte.ts';
import { AI_EXCERPT_MAX_CHARS } from '$lib/state/assistant.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { goToPlace, routeOfPlace, type Place } from './places.ts';
import type { RouteFields, Router } from './router.svelte.ts';

/**
 * The text selected in `editor`, a line a block, as the server reads the body
 * (`Body::text`): formulas by their LaTeX, no mention, reference or file, and no suggested
 * insertion. It takes an excerpt only of what it reads there itself.
 */
export function pickedText({ state }: TiptapEditor): string {
  let text = '';
  // Cells of a table are a range each, the last one picked first: read as the body has them.
  const ranges = state.selection.ranges.map(({ $from, $to }) => ({ from: $from.pos, to: $to.pos }));
  for (const { from, to } of ranges.toSorted((a, b) => a.from - b.from)) {
    state.doc.nodesBetween(from, to, (node, pos) => {
      if (node.isBlock || node.type.name === 'hardBreak') text += '\n';
      if (node.type.name === 'inlineMath' || node.type.name === 'blockMath') {
        text += String(node.attrs.latex ?? '');
      }
      if (node.isText && !node.marks.some((mark) => mark.type.name === 'suggestionInsert')) {
        text += (node.text ?? '').slice(Math.max(0, from - pos), to - pos);
      }
    });
  }
  const lines = text.split('\n').map((line) => line.trim());
  const picked = lines.filter((line) => line !== '').join('\n');
  return Array.from(picked).slice(0, AI_EXCERPT_MAX_CHARS).join('');
}

function placeOf(container: Exclude<DraftDestination, 'review'>): Place {
  const { id, kind, workspaceId } = container;
  return { kind: 'container', id, containerId: id, containerKind: kind, workspaceId };
}

export class AssistedBody {
  #held: { id: string; editor: TiptapEditor } | undefined;

  hold(id: string, editor: TiptapEditor): void {
    this.#held = { id, editor };
  }

  #editorOf(id: string): TiptapEditor | undefined {
    const held = this.#held;
    return held?.id === id && !held.editor.isDestroyed ? held.editor : undefined;
  }

  /** Puts a suggestion of the assistant at the end of the body, as the reader's own change. */
  async insert(id: string, markdown: string): Promise<boolean> {
    if (!this.#editorOf(id)) return false;
    // With the editor's code, not with the page's: only who takes a suggestion needs it.
    const { appendMarkdown } = await import('$lib/editor/append-markdown.ts');
    const editor = this.#editorOf(id);
    return editor !== undefined && appendMarkdown(editor, markdown);
  }

  /** What the drafts drawn up from the body of `id` need of the app. */
  drafts(workspace: Workspace, router: Router, id: string): AiDraftPlaces {
    const review: RouteFields = { workspaceId: workspace.info?.id, reviewsToday: true };
    return {
      workspace,
      picked: () => {
        const editor = this.#editorOf(id);
        return !editor || editor.state.selection.empty ? undefined : pickedText(editor);
      },
      hrefOf: (to) => router.href(to === 'review' ? review : routeOfPlace(router, placeOf(to))),
      go: (to) => {
        if (to === 'review') router.go(review);
        else goToPlace(router, placeOf(to));
      },
    };
  }
}
