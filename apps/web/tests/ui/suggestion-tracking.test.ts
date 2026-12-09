/**
 * 제안 mode tracks every local edit, not only the keys it handles: a cut, a word or
 * a line deleted with a modifier, Android's Backspace, a correction or an IME that
 * replaces chosen text, a drag. Backspace and Delete take a whole grapheme. What is
 * another editor's, an undo, or an accepted suggestion is not tracked again.
 */
import { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { formatSuggestionMeta, isBlockId } from '$lib/editor/schema-rules.ts';
import {
  acceptAllSuggestions,
  listSuggestions,
  SUGGEST_META,
  type EditorReviewMode,
} from '$lib/editor/suggestion-marks.ts';
import { generateId } from '$lib/editor/suggestion-tracking.ts';

const ALICE = '01930000-0000-7000-8000-00000000c001';
const BOB = '01930000-0000-7000-8000-00000000c002';

let editor: Editor | undefined;

afterEach(() => {
  editor?.destroy();
  editor = undefined;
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
    const html = '<p>one</p><p>two</p>';
    const event = new Event('paste', { bubbles: true, cancelable: true });
    const clipboardData = {
      getData: (type: string) => (type === 'text/html' ? html : ''),
      types: ['text/html'],
      files: [],
      items: [],
    };
    Object.defineProperty(event, 'clipboardData', { value: clipboardData });
    ed.view.dom.dispatchEvent(event);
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

describe('a suggestion’s identifier', () => {
  it('is random also where crypto.randomUUID is missing', () => {
    vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
    const [first, second] = [generateId(), generateId()];
    expect(isBlockId(first)).toBe(true);
    expect(isBlockId(second)).toBe(true);
    expect(first).not.toBe(second);
  });
});
