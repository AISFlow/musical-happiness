/**
 * A new thread is anchored where the text it quotes is when it is saved, followed
 * through every change made while the comment was written, and never in place of
 * another thread's anchor.
 */
import { Editor, getSchema } from '@tiptap/core';
import { prosemirrorJSONToYXmlFragment } from '@tiptap/y-tiptap';
import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import { BODY_FIELD } from '$lib/editor/body-editor.ts';
import BodyEditor from '$lib/editor/BodyEditor.svelte';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import {
  anchorThread,
  commentSelectionOf,
  findInlineCommentRange,
} from '$lib/editor/inline-comment-mark.ts';
import { encodeRange } from '$lib/editor/shared-place.ts';
import { InlineReviewBridge } from '$lib/features/card/inline-review-bridge.svelte.ts';

import { doc, paragraph, text } from '../support/body-docs.ts';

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

/** A body edited together, and its editor: written in, or only read. */
function shared(line: string, canWrite: boolean): { shared: Y.Doc; ed: Editor } {
  const made = new Y.Doc();
  const body = doc(paragraph(text(line)));
  prosemirrorJSONToYXmlFragment(getSchema(bodyExtensions()), body, made.getXmlFragment(BODY_FIELD));
  const { container } = render(BodyEditor, {
    doc: null,
    collab: made,
    canWrite,
    editable: canWrite,
  });
  const root = container.querySelector<HTMLElement & { editor?: Editor }>('.ProseMirror');
  if (!root?.editor) throw new Error('no editor');
  return { shared: made, ed: root.editor };
}

/** The text of the first line of a shared body, as another editor holds it. */
function firstText(of: Y.Doc): Y.XmlText {
  return (of.getXmlFragment(BODY_FIELD).get(0) as Y.XmlElement).get(0) as Y.XmlText;
}

/** Another editor types `letters` at the start of the first line, and the room sends it. */
function typedByAnother(into: Y.Doc, letters: string): void {
  const other = new Y.Doc();
  Y.applyUpdate(other, Y.encodeStateAsUpdate(into));
  const vector = Y.encodeStateVector(other);
  firstText(other).insert(0, letters);
  Y.applyUpdate(into, Y.encodeStateAsUpdate(other, vector), 'room');
  other.destroy();
}

/** Chooses the first `words` in the text, as the bubble hands them to the bridge. */
function choose(ed: Editor, words: string): ReturnType<typeof commentSelectionOf> & {} {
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

  it('keeps to its text when another editor types in the same line', () => {
    const { shared: body, ed } = shared('Confirm rollout safety before Friday.', true);
    const picked = choose(ed, 'rollout safety');
    expect(picked.held).toBeDefined();
    // The binding writes the changed line anew: a mapping of positions loses them.
    typedByAnother(body, 'Please ');
    expect(ed.state.doc.textContent).toBe('Please Confirm rollout safety before Friday.');
    expect(anchorThread(ed, A, picked)).toBe(true);
    expect(anchored(ed, A)).toBe('rollout safety');
  });

  it('is held for the server as two relative positions when the reader may not write', () => {
    const { shared: body, ed } = shared('Confirm rollout safety before Friday.', false);
    const picked = choose(ed, 'rollout safety');
    if (!picked.held) throw new Error('nothing held');
    const sent = encodeRange(picked.held);
    typedByAnother(body, 'Please ');
    const read = (base64: string) =>
      Y.createAbsolutePositionFromRelativePosition(
        Y.decodeRelativePosition(Uint8Array.from(atob(base64), (ch) => ch.charCodeAt(0))),
        body,
      );
    const [start, end] = [read(sent.start), read(sent.end)];
    expect(start?.type).toBe(firstText(body));
    expect([start?.index, end?.index]).toEqual([15, 29]);
  });
});

describe('a paste', () => {
  it('comes without the threads and suggestions it was copied with', () => {
    const ed = writing('Here: ');
    ed.commands.focus('end');
    const thread = '01930000-0000-7000-8000-00000000a0a1';
    const meta = [
      'data-suggestion-insert',
      'data-suggestion-id="01930000-0000-7000-8000-00000000d001"',
      'data-author-id="01930000-0000-7000-8000-00000000c001"',
      'data-created-at="2026-12-09T00:00:00.000Z"',
    ].join(' ');
    const event = new Event('paste', { bubbles: true, cancelable: true });
    const html = `<p><span data-inline-comment-thread="${thread}">quoted</span> and <ins ${meta}>offered</ins></p>`;
    const clipboardData = {
      getData: (type: string) => (type === 'text/html' ? html : ''),
      types: ['text/html'],
      files: [],
      items: [],
    };
    Object.defineProperty(event, 'clipboardData', { value: clipboardData });
    ed.view.dom.dispatchEvent(event);
    expect(ed.state.doc.textContent).toBe('Here: quoted and offered');
    const names = new Set<string>();
    ed.state.doc.descendants((node) => {
      for (const mark of node.marks) names.add(mark.type.name);
    });
    expect([...names]).toEqual([]);
  });
});

describe('a press on a mark of review', () => {
  it('is told with the thread or the suggestion pressed', async () => {
    const thread = '01930000-0000-7000-8000-00000000a0a2';
    const suggestion = '01930000-0000-7000-8000-00000000d002';
    const meta = `${suggestion}|01930000-0000-7000-8000-00000000c001|2026-12-09T00:00:00.000Z`;
    const onClickInlineThread = vi.fn();
    const onClickSuggestion = vi.fn();
    const { container } = render(BodyEditor, {
      doc: doc(
        paragraph(
          text('talked over', { type: 'inlineComment', attrs: { threadId: thread } }),
          text(' and '),
          text('offered', { type: 'suggestionInsert', attrs: { meta } }),
        ),
      ),
      editable: true,
      onClickInlineThread,
      onClickSuggestion,
    });
    const highlight = container.querySelector<HTMLElement>(
      `[data-inline-comment-thread="${thread}"]`,
    );
    const offered = container.querySelector<HTMLElement>(`[data-suggestion-id="${suggestion}"]`);
    if (!highlight || !offered) throw new Error('both marks drawn');
    await fireEvent.click(highlight);
    expect(onClickInlineThread).toHaveBeenCalledWith(thread, highlight);
    await fireEvent.click(offered);
    expect(onClickSuggestion).toHaveBeenCalledWith(suggestion, offered);
    expect(onClickInlineThread).toHaveBeenCalledTimes(1);
  });
});
