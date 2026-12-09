/**
 * 제안 mode tracks every local edit of text, not only the keys it handles: a cut, a word
 * or a line deleted with a modifier, Android's Backspace, a correction or an IME that
 * replaces chosen text, a drag. Backspace and Delete take a whole grapheme. What is
 * another editor's, an undo, or an accepted suggestion is not tracked again. A block
 * that takes no mark (an image, a file, a formula, a divider, code) is neither taken
 * out nor put in, and that is said.
 */
import { Editor } from '@tiptap/core';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { NodeSelection, TextSelection } from '@tiptap/pm/state';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { formatSuggestionMeta, isBlockId } from '$lib/editor/schema-rules.ts';
import {
  acceptAllSuggestions,
  acceptSuggestion,
  listSuggestions,
  rejectAllSuggestions,
  SUGGEST_META,
  type EditorReviewMode,
} from '$lib/editor/suggestion-marks.ts';
import { generateId } from '$lib/editor/suggestion-tracking.ts';

const ALICE = '01930000-0000-7000-8000-00000000c001';
const BOB = '01930000-0000-7000-8000-00000000c002';

let editor: Editor | undefined;
/** How often the editor said that an edit was not taken while suggesting. */
let refused = 0;

afterEach(() => {
  editor?.destroy();
  editor = undefined;
  refused = 0;
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

function suggesting(text: string, mode: EditorReviewMode = 'suggest', more: object[] = []): Editor {
  let id = 0;
  const host = document.createElement('div');
  document.body.append(host);
  editor = new Editor({
    element: host,
    content: {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text }] }, ...more],
    },
    extensions: bodyExtensions({
      suggest: {
        getMode: () => mode,
        getAuthorId: () => ALICE,
        newId: () => `01930000-0000-7000-8000-00000000d${String(++id).padStart(3, '0')}`,
        nowIso: () => '2026-12-09T00:00:00.000Z',
        onRefused: () => {
          refused += 1;
        },
      },
    }),
  });
  return editor;
}

/** The text of the first paragraph, each run with the suggestion marks it carries. */
function runs(ed: Editor): string[] {
  const out: string[] = [];
  ed.state.doc.descendants((node) => {
    if (!node.isText) return;
    const kinds = node.marks
      .map((mark) => mark.type.name)
      .filter((name) => name.startsWith('suggestion'));
    out.push(kinds.length > 0 ? `${kinds.join('+')}(${node.text ?? ''})` : (node.text ?? ''));
  });
  return out;
}

function caretAt(ed: Editor, pos: number): void {
  ed.view.dispatch(ed.state.tr.setSelection(TextSelection.create(ed.state.doc, pos)));
}

function press(ed: Editor, key: string, init: KeyboardEventInit = {}): boolean {
  return Boolean(
    ed.view.someProp('handleKeyDown', (f) =>
      f(ed.view, new KeyboardEvent('keydown', { key, ...init })),
    ),
  );
}

/** A paste of what a clipboard holds, as the browser hands it over; whether it was taken. */
function paste(ed: Editor, data: Record<string, string>, files: File[] = []): boolean {
  const event = new Event('paste', { bubbles: true, cancelable: true });
  const types = [...Object.keys(data), ...(files.length > 0 ? ['Files'] : [])];
  const clipboardData = { getData: (type: string) => data[type] ?? '', types, files, items: [] };
  Object.defineProperty(event, 'clipboardData', { value: clipboardData });
  ed.view.dom.dispatchEvent(event);
  return event.defaultPrevented;
}

function accepted(ed: Editor): string {
  const tr = ed.state.tr;
  acceptAllSuggestions(tr);
  return tr.doc.textContent;
}

describe('Backspace and Delete in 제안 mode', () => {
  it('strike a whole emoji, never half of its pair', () => {
    const ed = suggesting('a😀b');
    caretAt(ed, 4);
    expect(press(ed, 'Backspace')).toBe(true);
    expect(runs(ed)).toEqual(['a', 'suggestionDelete(😀)', 'b']);
    expect(accepted(ed)).toBe('ab');
    expect(ed.state.selection.from).toBe(2);
  });

  it('strike a whole grapheme forward, the caret after it', () => {
    const ed = suggesting('a👍🏽b');
    caretAt(ed, 2);
    expect(press(ed, 'Delete')).toBe(true);
    expect(runs(ed)).toEqual(['a', 'suggestionDelete(👍🏽)', 'b']);
    expect(ed.state.selection.from).toBe(2 + '👍🏽'.length);
  });
});

describe('edits 제안 mode does not handle itself', () => {
  it('a cut keeps the text, struck', () => {
    const ed = suggesting('Hello brave world');
    ed.view.dispatch(ed.state.tr.delete(7, 13).setMeta('uiEvent', 'cut'));
    expect(runs(ed)).toEqual(['Hello ', 'suggestionDelete(brave )', 'world']);
    expect(listSuggestions(ed.state.doc)).toHaveLength(1);
  });

  it('a paste keeps its paragraphs, and what it brings is marked', () => {
    const ed = suggesting('Hello');
    caretAt(ed, 6);
    paste(ed, { 'text/html': '<p>one</p><p>two</p>' });
    expect(ed.state.doc.childCount).toBe(2);
    expect(runs(ed)).toEqual(['Hello', 'suggestionInsert(one)', 'suggestionInsert(two)']);
  });

  it('a word deleted with a modifier is struck, and the next goes on before it', () => {
    const ed = suggesting('one two three');
    caretAt(ed, 14);
    // Alt+Backspace is left to the browser, which deletes the word before the caret.
    expect(press(ed, 'Backspace', { altKey: true })).toBe(false);
    ed.view.dispatch(ed.state.tr.delete(9, 14));
    expect(runs(ed)).toEqual(['one two ', 'suggestionDelete(three)']);
    expect(ed.state.selection.from).toBe(9);
    // Android's Backspace (`deleteContentBackward`), before the struck word now.
    ed.view.dispatch(ed.state.tr.delete(8, 9));
    expect(runs(ed)).toEqual(['one two', 'suggestionDelete( three)']);
    expect(ed.state.selection.from).toBe(8);
  });

  it('a correction or an IME replacing chosen text strikes it and marks what came in', () => {
    const ed = suggesting('due Friday.');
    ed.view.dispatch(ed.state.tr.insertText('Monday', 5, 11));
    expect(runs(ed)).toEqual(['due ', 'suggestionDelete(Friday)', 'suggestionInsert(Monday)', '.']);
    expect(accepted(ed)).toBe('due Monday.');
  });

  it('a drag strikes the text where it was and marks it where it went', () => {
    const ed = suggesting('alpha beta gamma');
    const slice = ed.state.doc.slice(7, 12);
    const tr = ed.state.tr.delete(7, 12);
    tr.replace(tr.mapping.map(17), tr.mapping.map(17), slice).setMeta('uiEvent', 'drop');
    ed.view.dispatch(tr);
    expect(accepted(ed)).toBe('alpha gammabeta ');
    expect(runs(ed)).toContain('suggestionDelete(beta )');
    expect(runs(ed)).toContain('suggestionInsert(beta )');
  });

  it('what a composition takes out is struck once it ends', () => {
    const ed = suggesting('pick this');
    const input = (ed.view as unknown as { input: { composing: boolean } }).input;
    input.composing = true;
    ed.view.dispatch(ed.state.tr.insertText('ㅎ', 6, 10));
    expect(ed.state.doc.textContent).toBe('pick ㅎ');
    ed.view.dispatch(ed.state.tr.insertText('한', 6, 7));
    input.composing = false;
    ed.view.dispatch(ed.state.tr);
    expect(runs(ed)).toEqual(['pick ', 'suggestionDelete(this)', 'suggestionInsert(한)']);
  });

  it('removing the writer’s own suggestion removes it', () => {
    const ed = suggesting('base');
    ed.view.dispatch(ed.state.tr.insertText(' added', 5));
    expect(runs(ed)).toEqual(['base', 'suggestionInsert( added)']);
    ed.view.dispatch(ed.state.tr.delete(5, 11).setMeta('uiEvent', 'cut'));
    expect(runs(ed)).toEqual(['base']);
  });
});

describe('what another suggested, and code', () => {
  /** A line with Bob's suggested insertion of `foo ` in it, as the room brings it. */
  function bobSuggested(): Editor {
    const ed = suggesting('keep  end');
    const mark = ed.schema.marks.suggestionInsert?.create({
      meta: formatSuggestionMeta({
        suggestionId: '01930000-0000-7000-8000-00000000b001',
        authorId: BOB,
        createdAt: '2026-12-08T00:00:00.000Z',
      }),
    });
    if (!mark) throw new Error('no suggestionInsert mark');
    const tr = ed.state.tr.insert(6, ed.schema.text('foo ', [mark]));
    ed.view.dispatch(tr.setMeta('y-sync$', { isChangeOrigin: true }));
    expect(runs(ed)).toEqual(['keep ', 'suggestionInsert(foo )', ' end']);
    return ed;
  }

  it('deleting another’s suggested insertion rejects it, never takes it as written', () => {
    const ed = bobSuggested();
    caretAt(ed, 9);
    expect(press(ed, 'Backspace')).toBe(true);
    expect(runs(ed)).toEqual(['keep ', 'suggestionInsert(fo )', ' end']);
    ed.view.dispatch(ed.state.tr.delete(6, 9).setMeta('uiEvent', 'cut'));
    expect(runs(ed)).toEqual(['keep  end']);
    expect(accepted(ed)).toBe('keep  end');
  });

  it('a cut over another’s suggested insertion and plain text rejects the one, strikes the other', () => {
    const ed = bobSuggested();
    ed.view.dispatch(ed.state.tr.delete(2, 10).setMeta('uiEvent', 'cut'));
    expect(runs(ed)).toEqual(['k', 'suggestionDelete(eep )', ' end']);
    expect(accepted(ed)).toBe('k end');
  });

  it('the text of a code block stays as it is', () => {
    const ed = suggesting('before', 'suggest', [
      { type: 'codeBlock', content: [{ type: 'text', text: 'let x = 1;' }] },
    ]);
    const code = ed.state.doc.child(0).nodeSize + 1;
    ed.view.dispatch(ed.state.tr.insertText('y', code + 4, code + 5));
    ed.view.dispatch(ed.state.tr.delete(3, code + 3));
    expect(ed.state.doc.child(1).textContent).toBe('let x = 1;');
    expect(ed.state.doc.child(0).textContent).toBe('before');
  });
});

describe('what 제안 mode leaves alone', () => {
  it('an edit while editing, another editor’s, and an accepted suggestion', () => {
    const plain = suggesting('keep it', 'edit');
    plain.view.dispatch(plain.state.tr.delete(6, 8));
    expect(runs(plain)).toEqual(['keep ']);
    plain.destroy();
    const ed = suggesting('keep it');
    ed.view.dispatch(ed.state.tr.delete(6, 8).setMeta('y-sync$', { isChangeOrigin: true }));
    expect(runs(ed)).toEqual(['keep ']);
    ed.view.dispatch(ed.state.tr.insertText('!', 6));
    const accept = ed.state.tr;
    acceptAllSuggestions(accept);
    expect(accept.getMeta(SUGGEST_META)).toBe(true);
    ed.view.dispatch(accept);
    expect(runs(ed)).toEqual(['keep !']);
  });
});

describe('a suggestion over a paragraph break', () => {
  it('accepted, a cut over two paragraphs takes the break too', () => {
    const ed = suggesting('Hello world', 'suggest', [
      { type: 'paragraph', content: [{ type: 'text', text: 'Foo bar' }] },
    ]);
    ed.view.dispatch(ed.state.tr.delete(7, 17).setMeta('uiEvent', 'cut'));
    expect(runs(ed)).toEqual([
      'Hello ',
      'suggestionDelete(world)',
      'suggestionDelete(Foo)',
      ' bar',
    ]);
    const [cut] = listSuggestions(ed.state.doc);
    const accept = ed.state.tr;
    expect(acceptSuggestion(accept, cut?.id ?? '')).toBe(true);
    expect(accept.doc.childCount).toBe(1);
    expect(accept.doc.textContent).toBe('Hello  bar');
    // Rejected, the two paragraphs are as they were.
    const reject = ed.state.tr;
    rejectAllSuggestions(reject);
    expect(reject.doc.childCount).toBe(2);
    expect(reject.doc.textContent).toBe('Hello worldFoo bar');
  });

  it('rejected, a paste of paragraphs leaves the line it went into whole', () => {
    const ed = suggesting('ab');
    caretAt(ed, 2);
    paste(ed, { 'text/html': '<p>X</p><p></p><p>Y</p>' });
    expect(ed.state.doc.childCount).toBeGreaterThan(1);
    const reject = ed.state.tr;
    expect(rejectAllSuggestions(reject)).toBe(true);
    expect(reject.doc.childCount).toBe(1);
    expect(reject.doc.textContent).toBe('ab');
  });

  it('two suggestions on either side of a break leave it', () => {
    const ed = suggesting('Hello world', 'suggest', [
      { type: 'paragraph', content: [{ type: 'text', text: 'Foo bar' }] },
    ]);
    caretAt(ed, 12);
    for (let key = 0; key < 5; key += 1) press(ed, 'Backspace');
    caretAt(ed, 14);
    for (let key = 0; key < 3; key += 1) press(ed, 'Delete');
    expect(listSuggestions(ed.state.doc)).toHaveLength(2);
    const accept = ed.state.tr;
    acceptAllSuggestions(accept);
    expect(accept.doc.childCount).toBe(2);
    expect(accept.doc.textContent).toBe('Hello  bar');
  });
});

/** A paragraph of text. */
const line = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });

/** Where the first node of `type` is, and the node. */
function find(ed: Editor, type: string): { pos: number; node: ProseMirrorNode } {
  let found: { pos: number; node: ProseMirrorNode } | undefined;
  ed.state.doc.descendants((node, pos) => {
    if (!found && node.type.name === type) found = { pos, node };
    return !found;
  });
  if (!found) throw new Error(`no ${type} in the document`);
  return found;
}

/** The document is as it was, nothing is suggested, and the editor said why, once. */
function leftAsItWas(ed: Editor, was: ProseMirrorNode): void {
  expect(ed.state.doc.eq(was)).toBe(true);
  expect(listSuggestions(ed.state.doc)).toEqual([]);
  expect(refused).toBe(1);
  // Neither a reviewer's accepting nor rejecting has anything to take: the block stays.
  const accept = ed.state.tr;
  expect(acceptAllSuggestions(accept)).toBe(false);
  const reject = ed.state.tr;
  expect(rejectAllSuggestions(reject)).toBe(false);
}

describe('a block that takes no suggestion mark, while suggesting', () => {
  const VIEW = '01930000-0000-7000-8000-00000000f001';
  const PAGE = '01930000-0000-7000-8000-00000000f002';

  it.each([
    ['an image', { type: 'image', attrs: { fileId: 'photo.png' } }],
    ['a file', { type: 'file', attrs: { fileId: 'report.pdf' } }],
    ['a formula', { type: 'blockMath', attrs: { latex: 'x^2' } }],
    ['a divider', { type: 'horizontalRule' }],
    ['a board view', { type: 'boardView', attrs: { viewId: VIEW } }],
    ['a transclusion', { type: 'transclusion', attrs: { id: PAGE } }],
  ])('%s chosen and deleted stays, and that is said', (_kind, block) => {
    const ed = suggesting('before', 'suggest', [block, line('after')]);
    const was = ed.state.doc;
    const { pos } = find(ed, block.type);
    ed.view.dispatch(ed.state.tr.setSelection(NodeSelection.create(ed.state.doc, pos)));
    // Backspace on a chosen block is the editor's own deletion of the selection.
    press(ed, 'Backspace');
    leftAsItWas(ed, was);
  });

  it('a file inside a list entry, deleted by its own control, stays', () => {
    const ed = suggesting('before', 'suggest', [
      {
        type: 'bulletList',
        content: [
          {
            type: 'listItem',
            content: [line('entry'), { type: 'file', attrs: { fileId: 'notes.txt' } }],
          },
        ],
      },
    ]);
    const was = ed.state.doc;
    const { pos, node } = find(ed, 'file');
    ed.view.dispatch(ed.state.tr.delete(pos, pos + node.nodeSize));
    leftAsItWas(ed, was);
  });

  it('a cut over text and a divider takes neither', () => {
    const ed = suggesting('before', 'suggest', [{ type: 'horizontalRule' }, line('after')]);
    const was = ed.state.doc;
    const { pos } = find(ed, 'horizontalRule');
    ed.view.dispatch(ed.state.tr.delete(3, pos + 4).setMeta('uiEvent', 'cut'));
    leftAsItWas(ed, was);
  });

  it('Backspace over text and a formula strikes nothing', () => {
    const ed = suggesting('before', 'suggest', [
      { type: 'blockMath', attrs: { latex: 'x^2' } },
      line('after'),
    ]);
    const was = ed.state.doc;
    const { pos } = find(ed, 'blockMath');
    ed.view.dispatch(ed.state.tr.setSelection(TextSelection.create(ed.state.doc, 3, pos + 4)));
    expect(press(ed, 'Backspace')).toBe(true);
    leftAsItWas(ed, was);
  });

  it.each([
    ['a divider', '<p>one</p><hr><p>two</p>'],
    ['a code block', '<p>one</p><pre><code>let x = 1;</code></pre><p>two</p>'],
    ['an image', '<img data-file-id="photo.png">'],
    ['a file', '<div data-file-block data-file-id="report.pdf"></div>'],
  ])('a paste that brings %s puts nothing in', (_kind, html) => {
    const ed = suggesting('Hello');
    caretAt(ed, 6);
    const was = ed.state.doc;
    paste(ed, { 'text/html': html });
    leftAsItWas(ed, was);
  });

  it('a divider made from the slash menu is not put in', () => {
    const ed = suggesting('Hello');
    caretAt(ed, 6);
    const was = ed.state.doc;
    ed.commands.setHorizontalRule();
    leftAsItWas(ed, was);
  });

  it('a file pasted is not uploaded', () => {
    const ed = suggesting('Hello');
    const file = new File(['x'], 'photo.png', { type: 'image/png' });
    expect(paste(ed, {}, [file])).toBe(true);
    expect(refused).toBe(1);
  });

  it('an image’s description still changes, and in 편집 mode the image goes', () => {
    const ed = suggesting('before', 'suggest', [{ type: 'image', attrs: { fileId: 'photo.png' } }]);
    const { pos } = find(ed, 'image');
    ed.view.dispatch(
      ed.state.tr.setNodeMarkup(pos, undefined, { fileId: 'photo.png', alt: 'A cat' }),
    );
    expect(find(ed, 'image').node.attrs.alt).toBe('A cat');
    expect(refused).toBe(0);
    ed.destroy();
    const plain = suggesting('before', 'edit', [{ type: 'image', attrs: { fileId: 'photo.png' } }]);
    plain.view.dispatch(plain.state.tr.delete(pos, pos + 1));
    expect(plain.state.doc.childCount).toBe(1);
    expect(refused).toBe(0);
  });
});

describe('a suggestion’s identifier', () => {
  it('is random also where crypto.randomUUID is missing', () => {
    vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
    const [first, second] = [generateId(), generateId()];
    expect(isBlockId(first)).toBe(true);
    expect(isBlockId(second)).toBe(true);
    expect(first).not.toBe(second);
  });
});
