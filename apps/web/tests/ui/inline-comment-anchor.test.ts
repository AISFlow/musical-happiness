/**
 * A new thread is anchored where the text it quotes is when it is saved, followed
 * through every change made while the comment was written, and never in place of
 * another thread's anchor.
 */
import { Editor } from '@tiptap/core';
import { afterEach, describe, expect, it } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import {
  anchorThread,
  commentSelectionOf,
  findInlineCommentRange,
} from '$lib/editor/inline-comment-mark.ts';
import { InlineReviewBridge } from '$lib/features/card/inline-review-bridge.svelte.ts';

const A = '01930000-0000-7000-8000-00000000e001';
const B = '01930000-0000-7000-8000-00000000e002';

let editor: Editor | undefined;

afterEach(() => {
  editor?.destroy();
  editor = undefined;
  document.body.replaceChildren();
});

function writing(text: string): Editor {
  const host = document.createElement('div');
  document.body.append(host);
  editor = new Editor({
    element: host,
    content: { type: 'doc', content: [{ type: 'paragraph', content: [{ type: 'text', text }] }] },
    extensions: bodyExtensions({}),
  });
  return editor;
}

/** Chooses the first `words` in the text, as the bubble hands them to the bridge. */
function choose(ed: Editor, words: string): { from: number; to: number; quote: string } {
  const from = ed.state.doc.textContent.indexOf(words) + 1;
  ed.commands.setTextSelection({ from, to: from + words.length });
  const picked = commentSelectionOf(ed);
  if (!picked) throw new Error(`nothing chosen of ${words}`);
  return picked;
}

function anchored(ed: Editor, threadId: string): string | undefined {
  const range = findInlineCommentRange(ed.state.doc, threadId);
  return range ? ed.state.doc.textBetween(range.from, range.to) : undefined;
}

describe('a new thread’s anchor', () => {
  it('follows the text it quotes through what others typed meanwhile', () => {
    const ed = writing('Confirm rollout safety before Friday.');
    const bridge = new InlineReviewBridge();
    bridge.requestComment(choose(ed, 'rollout safety'));
    const typed = ed.state.tr.insertText('Please ', 1);
    ed.view.dispatch(typed);
    bridge.follow(typed.mapping);
    const picked = bridge.pendingSelection;
    if (!picked) throw new Error('the comment is still being written');
    expect(anchorThread(ed, A, picked)).toBe(true);
    expect(anchored(ed, A)).toBe('rollout safety');
  });

  it('is not put down where the quoted text was changed', () => {
    const ed = writing('Confirm rollout safety before Friday.');
    const bridge = new InlineReviewBridge();
    const picked = choose(ed, 'rollout safety');
    bridge.requestComment(picked);
    const typed = ed.state.tr.insertText('X', picked.from + 3);
    ed.view.dispatch(typed);
    bridge.follow(typed.mapping);
    expect(anchorThread(ed, A, bridge.pendingSelection ?? picked)).toBe(false);
    expect(anchored(ed, A)).toBeUndefined();
  });

  it('goes around another thread’s anchor, which stays whole', () => {
    const ed = writing('We rely on the key assumption here.');
    expect(anchorThread(ed, A, choose(ed, 'key'))).toBe(true);
    expect(anchorThread(ed, B, choose(ed, 'the key assumption'))).toBe(true);
    expect(anchored(ed, A)).toBe('key');
    const marked: string[] = [];
    ed.state.doc.descendants((node) => {
      if (node.marks.some((mark) => mark.attrs.threadId === B)) marked.push(node.text ?? '');
    });
    expect(marked).toEqual(['the ', ' assumption']);
  });

  it('is not put down over text that is all another thread’s', () => {
    const ed = writing('We rely on the key assumption here.');
    expect(anchorThread(ed, A, choose(ed, 'key assumption'))).toBe(true);
    expect(anchorThread(ed, B, choose(ed, 'key'))).toBe(false);
    expect(anchored(ed, A)).toBe('key assumption');
  });
});
