/**
 * Tests for inline comment highlight marks and Suggest Edits (`제안 모드`):
 * tracked insertions, deletions, replacements, same-author uncommitted insertion
 * erasure, single & bulk Accept/Reject, Yjs sync round-trip, and read-only render.
 */
import { Editor } from '@tiptap/core';
import { prosemirrorToYXmlFragment, yXmlFragmentToProseMirrorRootNode } from '@tiptap/y-tiptap';
import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { findInlineCommentRange } from '$lib/editor/inline-comment-mark.ts';
import { renderBody } from '$lib/editor/render.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import {
  acceptAllSuggestions,
  acceptSuggestion,
  listSuggestions,
  rejectAllSuggestions,
  rejectSuggestion,
  type EditorReviewMode,
} from '$lib/editor/suggestion-marks.ts';

const ALICE = '01930000-0000-7000-8000-00000000c001';
const BOB = '01930000-0000-7000-8000-00000000c002';
const THREAD_ID = '01930000-0000-7000-8000-00000000e001';

function createSuggestEditor(initialText: string, initialMode: EditorReviewMode = 'suggest') {
  let mode: EditorReviewMode = initialMode;
  let authorId: string = ALICE;
  let idSeq = 1;
  let clockMs = 0;
  const host = document.createElement('div');
  document.body.append(host);
  const editor = new Editor({
    element: host,
    content: {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: initialText }] }],
    },
    extensions: bodyExtensions({
      suggest: {
        getMode: () => mode,
        getAuthorId: () => authorId,
        newId: () => `01930000-0000-7000-8000-00000000d${String(idSeq++).padStart(3, '0')}`,
        nowIso: () => `2026-12-09T00:00:00.${String(++clockMs).padStart(3, '0')}Z`,
      },
    }),
  });
  return {
    editor,
    setMode: (next: EditorReviewMode) => {
      mode = next;
    },
    setAuthor: (next: string) => {
      authorId = next;
    },
    destroy: () => {
      editor.destroy();
      host.remove();
    },
  };
}

function typeText(editor: Editor, from: number, to: number, text: string): boolean {
  return Boolean(
    editor.view.someProp('handleTextInput', (f) =>
      f(editor.view, from, to, text, () => editor.state.tr.insertText(text, from, to)),
    ),
  );
}

describe('Suggest Edits marks and transactions', () => {
  it('tracks typing as suggestionInsert and coalesces adjacent characters by the same author', () => {
    const ctx = createSuggestEditor('Hello world');
    try {
      const { editor } = ctx;
      const handled1 = typeText(editor, 7, 7, 'dear');
      expect(handled1).toBe(true);
      const handled2 = typeText(editor, 11, 11, ' ');
      expect(handled2).toBe(true);

      const suggestions = listSuggestions(editor.state.doc);
      expect(suggestions).toHaveLength(1);
      expect(suggestions[0]?.kind).toBe('insert');
      expect(suggestions[0]?.authorId).toBe(ALICE);
      expect(suggestions[0]?.insertedText).toBe('dear ');
      expect(editor.view.dom.querySelectorAll('ins[data-suggestion-insert]')).toHaveLength(1);
      expect(editor.getText()).toBe('Hello dear world');

      const stored = toStoredDoc(editor.getJSON() as DocNode);
      expect(validateDoc(stored)).toEqual([]);
    } finally {
      ctx.destroy();
    }
  });

  it('tracks Backspace as suggestionDelete on existing prose and erases uncommitted same-author inserts', () => {
    const ctx = createSuggestEditor('Alpha');
    try {
      const { editor } = ctx;
      // Insert "!" at end as Alice, then Backspace immediately -> erased, NOT marked deleted!
      typeText(editor, 6, 6, '!');
      expect(listSuggestions(editor.state.doc)).toHaveLength(1);
      editor.commands.setTextSelection(7);
      editor.view.someProp('handleKeyDown', (f) =>
        f(editor.view, new KeyboardEvent('keydown', { key: 'Backspace' })),
      );
      expect(editor.getText()).toBe('Alpha');
      expect(listSuggestions(editor.state.doc)).toHaveLength(0);

      // Now Backspace over committed prose "a" -> marked as suggestionDelete, prose preserved!
      editor.commands.setTextSelection(6);
      editor.view.someProp('handleKeyDown', (f) =>
        f(editor.view, new KeyboardEvent('keydown', { key: 'Backspace' })),
      );
      const suggestions = listSuggestions(editor.state.doc);
      expect(suggestions).toHaveLength(1);
      expect(suggestions[0]?.kind).toBe('delete');
      expect(suggestions[0]?.deletedText).toBe('a');
      expect(editor.getText()).toBe('Alpha');
    } finally {
      ctx.destroy();
    }
  });

  it('tracks selected-text replacement as one atomic replace suggestion and supports Accept / Reject', () => {
    const ctx = createSuggestEditor('Old clause here');
    try {
      const { editor } = ctx;
      // Replace "Old" (positions 1..4) with "New"
      typeText(editor, 1, 4, 'New');
      const list = listSuggestions(editor.state.doc);
      expect(list).toHaveLength(1);
      expect(list[0]?.kind).toBe('replace');
      expect(list[0]?.deletedText).toBe('Old');
      expect(list[0]?.insertedText).toBe('New');

      // Rejecting reverts insertion and restores original prose.
      const first = list[0];
      if (!first) throw new Error('expected replacement suggestion');
      const rejectTr = editor.state.tr;
      expect(rejectSuggestion(rejectTr, first.id)).toBe(true);
      editor.view.dispatch(rejectTr);
      expect(editor.getText()).toBe('Old clause here');
      expect(listSuggestions(editor.state.doc)).toHaveLength(0);

      // Replace again and Accept -> deletes old text and unwraps inserted text.
      typeText(editor, 1, 4, 'Updated');
      const again = listSuggestions(editor.state.doc);
      const second = again[0];
      if (!second) throw new Error('expected second suggestion');
      const acceptTr = editor.state.tr;
      expect(acceptSuggestion(acceptTr, second.id)).toBe(true);
      editor.view.dispatch(acceptTr);
      expect(editor.getText()).toBe('Updated clause here');
      expect(listSuggestions(editor.state.doc)).toHaveLength(0);
    } finally {
      ctx.destroy();
    }
  });

  it('supports bulk acceptAllSuggestions and rejectAllSuggestions across multiple authors', () => {
    const ctx = createSuggestEditor('One Two');
    try {
      const { editor, setAuthor } = ctx;
      typeText(editor, 1, 1, 'Zero ');
      setAuthor(BOB);
      editor.commands.setTextSelection({ from: 10, to: 13 });
      editor.view.someProp('handleKeyDown', (f) =>
        f(editor.view, new KeyboardEvent('keydown', { key: 'Backspace' })),
      );
      expect(listSuggestions(editor.state.doc)).toHaveLength(2);

      const tr = editor.state.tr;
      expect(acceptAllSuggestions(tr)).toBe(true);
      editor.view.dispatch(tr);
      expect(editor.getText()).toBe('Zero One ');
      expect(listSuggestions(editor.state.doc)).toHaveLength(0);

      // Add another suggestion and bulk-reject it.
      typeText(editor, 1, 1, 'Draft ');
      expect(listSuggestions(editor.state.doc)).toHaveLength(1);
      const rejTr = editor.state.tr;
      expect(rejectAllSuggestions(rejTr)).toBe(true);
      editor.view.dispatch(rejTr);
      expect(editor.getText()).toBe('Zero One ');
      expect(listSuggestions(editor.state.doc)).toHaveLength(0);
    } finally {
      ctx.destroy();
    }
  });

  it('syncs inlineComment and suggestion marks cleanly over Yjs and renders identically in BodyView', () => {
    const ctx = createSuggestEditor('Review sentence');
    try {
      const { editor } = ctx;
      editor.chain().setTextSelection({ from: 1, to: 7 }).setInlineComment(THREAD_ID).run();
      expect(findInlineCommentRange(editor.state.doc, THREAD_ID)).toEqual({ from: 1, to: 7 });

      typeText(editor, 16, 16, ' updated');

      // Round-trip over Yjs between two Y.Doc instances.
      const writerDoc = new Y.Doc();
      prosemirrorToYXmlFragment(editor.state.doc, writerDoc.getXmlFragment('default'));
      const peerDoc = new Y.Doc();
      Y.applyUpdate(peerDoc, Y.encodeStateAsUpdate(writerDoc));
      const peerNode = yXmlFragmentToProseMirrorRootNode(
        peerDoc.getXmlFragment('default'),
        editor.schema,
      );
      const stored = toStoredDoc(peerNode.toJSON() as DocNode);
      expect(validateDoc(stored)).toEqual([]);

      const rendered = renderBody(stored);
      expect(rendered.ok).toBe(true);
      if (rendered.ok) {
        const container = document.createElement('div');
        container.append(rendered.fragment);
        const commentSpan = container.querySelector(`[data-inline-comment-thread="${THREAD_ID}"]`);
        expect(commentSpan?.textContent).toBe('Review');
        const insEl = container.querySelector('ins[data-suggestion-insert]');
        expect(insEl?.textContent).toBe(' updated');
        expect(insEl?.getAttribute('data-author-id')).toBe(ALICE);
      }
    } finally {
      ctx.destroy();
    }
  });
});
