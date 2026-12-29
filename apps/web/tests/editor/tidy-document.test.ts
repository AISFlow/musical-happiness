/**
 * Whole-document tidying (`body-tidy.ts`) over a real ProseMirror schema + history and
 * the real `tidyrs-wasm` binary: trailing spaces/tabs, collapsing 3+ empty paragraphs,
 * multi-block code formatting with syntax-error skipping, 1-step Undo, concurrent-edit
 * abort, and read-only refusal. A block alone is in `tidy.test.ts`.
 */
import { getSchema } from '@tiptap/core';
import { history, undo } from '@tiptap/pm/history';
import { Node as DocumentNode } from '@tiptap/pm/model';
import { EditorState, type Transaction } from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { isTidyShortcut, tidyDocument } from '$lib/editor/body-tidy.ts';
import { useTidyFormatter, type TidyFormatter } from '$lib/editor/code-tidy.ts';
import { formatCodeSync } from '$lib/editor/code-tidy-worker.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';

import { bullets, code, doc, heading, item, paragraph, quote, text } from '../support/body-docs.ts';

const schema = getSchema(bodyExtensions());

function inProcessFormatter(): TidyFormatter & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    ready: () => Promise.resolve(true),
    format: (lang, source) => {
      calls.push(`${lang}:${source}`);
      return Promise.resolve(formatCodeSync(lang, source));
    },
    stop: () => undefined,
  };
}

/** Minimal headless ProseMirror view backed by real `EditorState` and `history()`. */
function headlessView(content: DocNode, editable = true) {
  let state = EditorState.create({
    doc: DocumentNode.fromJSON(schema, content),
    plugins: [history()],
  });
  let dispatches = 0;
  let docDispatches = 0;
  const view = {
    get state() {
      return state;
    },
    editable,
    isDestroyed: false,
    dispatch(tr: Transaction) {
      dispatches += 1;
      if (tr.docChanged) docDispatches += 1;
      state = state.apply(tr);
    },
  } as unknown as EditorView & { editable: boolean; isDestroyed: boolean };

  return {
    view,
    get dispatches() {
      return dispatches;
    },
    get docDispatches() {
      return docDispatches;
    },
    stored: (): DocNode => toStoredDoc(state.doc.toJSON() as DocNode),
    undoOnce: (): boolean =>
      undo(state, (tr) => {
        state = state.apply(tr);
      }),
  };
}

afterEach(() => {
  vi.useRealTimers();
  useTidyFormatter(undefined);
});

describe('whole-document tidyDocument', () => {
  it('strips trailing whitespace, collapses 3+ empty paragraphs, formats multiple code blocks, skips broken/unsupported ones, and undoes in 1 step', async () => {
    useTidyFormatter(inProcessFormatter());

    const original = doc(
      heading(1, text('Title   ')),
      paragraph(text('Line one  '), { type: 'hardBreak' }, text('Line two\t ')),
      paragraph(text('Inline '), text('code ', { type: 'code' })),
      paragraph(),
      paragraph(text('   ')),
      paragraph(),
      paragraph(),
      paragraph(text('Two blanks stay below')),
      paragraph(),
      paragraph(),
      bullets(item(paragraph(text('Bullet item  \t')))),
      quote(paragraph(text('Quoted   '))),
      code('json', '{"z":1,"a":[1,2,3]}'),
      code('ts', 'const   x:number=1'),
      code('json', '{"broken": }'),
      code('rust', 'fn main() {   let x = 1;   }'),
      code('mermaid', 'graph TD\n  A --> B   '),
    );

    const harness = headlessView(original);
    const before = harness.stored();
    const report = await tidyDocument(harness.view);

    expect(report).toEqual({
      outcome: 'tidied',
      changed: true,
      skippedCodeBlocks: 1,
    });
    // Everything applied in exactly ONE doc-changing ProseMirror transaction.
    expect(harness.docDispatches).toBe(1);

    const after = harness.stored();
    expect(validateDoc(after)).toEqual([]);
    expect(after).toEqual(
      doc(
        heading(1, text('Title')),
        paragraph(text('Line one'), { type: 'hardBreak' }, text('Line two')),
        // Trailing space inside inline code mark is preserved.
        paragraph(text('Inline '), text('code ', { type: 'code' })),
        // 4 consecutive empty/whitespace paragraphs collapsed to 1.
        paragraph(),
        paragraph(text('Two blanks stay below')),
        // 2 consecutive empty paragraphs stay intact.
        paragraph(),
        paragraph(),
        bullets(item(paragraph(text('Bullet item')))),
        quote(paragraph(text('Quoted'))),
        code('json', '{ "z": 1, "a": [1, 2, 3] }'),
        code('ts', 'const x: number = 1;'),
        // Broken JSON block untouched.
        code('json', '{"broken": }'),
        // Unsupported language & mermaid diagram untouched.
        code('rust', 'fn main() {   let x = 1;   }'),
        code('mermaid', 'graph TD\n  A --> B   '),
      ),
    );

    // One single Cmd+Z / undo restores the entire original document.
    expect(harness.undoOnce()).toBe(true);
    expect(harness.stored()).toEqual(before);

    // Running again after tidying reports unchanged with 0 dispatches.
    const secondRun = headlessView(after);
    const secondReport = await tidyDocument(secondRun.view);
    expect(secondReport).toEqual({
      outcome: 'unchanged',
      changed: false,
      skippedCodeBlocks: 1,
    });
    expect(secondRun.dispatches).toBe(0);
  });

  it('aborts safely without overwriting when the document changes during async code formatting', async () => {
    let release!: () => void;
    useTidyFormatter({
      ready: () => Promise.resolve(true),
      format: (lang, source) =>
        new Promise((resolve) => {
          release = () => {
            resolve(formatCodeSync(lang, source));
          };
        }),
      stop: () => undefined,
    });

    const harness = headlessView(doc(paragraph(text('hello   ')), code('json', '{"a":1}')));
    const pending = tidyDocument(harness.view);

    await vi.waitFor(() => {
      expect(release).toBeDefined();
    });

    // User edits the document while async formatting is in flight.
    harness.view.dispatch(harness.view.state.tr.insertText('!', 6));
    const afterUserEdit = harness.stored();
    release();

    const report = await pending;
    expect(report).toEqual({ outcome: 'changed', changed: false, skippedCodeBlocks: 0 });
    expect(harness.stored()).toEqual(afterUserEdit);
  });

  it('refuses to run on a read-only editor', async () => {
    const formatter = inProcessFormatter();
    useTidyFormatter(formatter);
    const harness = headlessView(doc(paragraph(text('hello   ')), code('json', '{"a":1}')), false);
    const before = harness.stored();
    const report = await tidyDocument(harness.view);
    expect(report).toEqual({ outcome: 'readonly', changed: false, skippedCodeBlocks: 0 });
    expect(harness.dispatches).toBe(0);
    expect(harness.stored()).toEqual(before);
    expect(formatter.calls).toEqual([]);
  });

  it('leaves Svelte 5 code blocks completely untouched without invoking the formatter', async () => {
    const formatter = inProcessFormatter();
    useTidyFormatter(formatter);
    const svelteSource = [
      '<button onclick={() => { if (a > b) count += 1; }}>Go</button>',
      '<input bind:value={x} />',
      '<button {onclick} disabled={!ok}>Save</button>',
    ].join('\n');
    const harness = headlessView(doc(paragraph(text('Svelte')), code('svelte', svelteSource)));
    const report = await tidyDocument(harness.view);
    expect(report).toEqual({ outcome: 'unchanged', changed: false, skippedCodeBlocks: 0 });
    expect(formatter.calls).toEqual([]);
    expect(harness.stored()).toEqual(doc(paragraph(text('Svelte')), code('svelte', svelteSource)));
  });

  it('isolates tidyDocument in its own ProseMirror undo group from immediate typing before and after', async () => {
    useTidyFormatter(inProcessFormatter());
    const harness = headlessView(doc(paragraph(text('hi')), code('json', '{"a":1}')));

    // Immediate typing before tidy (within 500ms newGroupDelay).
    harness.view.dispatch(harness.view.state.tr.insertText('!', 3));
    expect(harness.stored()).toEqual(doc(paragraph(text('hi!')), code('json', '{"a":1}')));

    // Tidy immediately afterwards.
    const report = await tidyDocument(harness.view);
    expect(report).toEqual({ outcome: 'tidied', changed: true, skippedCodeBlocks: 0 });
    expect(harness.stored()).toEqual(doc(paragraph(text('hi!')), code('json', '{ "a": 1 }')));

    // Immediate typing after tidy (still within 500ms newGroupDelay).
    harness.view.dispatch(harness.view.state.tr.insertText('?', 4));
    expect(harness.stored()).toEqual(doc(paragraph(text('hi!?')), code('json', '{ "a": 1 }')));

    // 1st undo reverts only post-tidy typing ('?').
    expect(harness.undoOnce()).toBe(true);
    expect(harness.stored()).toEqual(doc(paragraph(text('hi!')), code('json', '{ "a": 1 }')));

    // 2nd undo reverts only the tidy step, preserving pre-tidy typing ('!').
    expect(harness.undoOnce()).toBe(true);
    expect(harness.stored()).toEqual(doc(paragraph(text('hi!')), code('json', '{"a":1}')));

    // 3rd undo reverts pre-tidy typing ('!').
    expect(harness.undoOnce()).toBe(true);
    expect(harness.stored()).toEqual(doc(paragraph(text('hi')), code('json', '{"a":1}')));
  });

  it('recognizes Mod-Alt-F across platforms and Korean layouts while ignoring Shift, AltGr, and IME', () => {
    const key = (init: Partial<KeyboardEvent>): KeyboardEvent =>
      ({
        key: 'f',
        code: 'KeyF',
        ctrlKey: false,
        metaKey: false,
        altKey: true,
        shiftKey: false,
        isComposing: false,
        getModifierState: () => false,
        ...init,
      }) as KeyboardEvent;

    expect(isTidyShortcut(key({ ctrlKey: true }), 'Linux')).toBe(true);
    expect(isTidyShortcut(key({ metaKey: true }), 'MacIntel')).toBe(true);
    // Korean keyboard layout reports `ㄹ` with `KeyF`.
    expect(isTidyShortcut(key({ ctrlKey: true, key: 'ㄹ', code: 'KeyF' }), 'Linux')).toBe(true);
    expect(isTidyShortcut(key({ ctrlKey: true, shiftKey: true }), 'Linux')).toBe(false);
    expect(isTidyShortcut(key({ ctrlKey: true, isComposing: true }), 'Linux')).toBe(false);
    expect(
      isTidyShortcut(
        key({ ctrlKey: true, getModifierState: (name) => name === 'AltGraph' }),
        'Linux',
      ),
    ).toBe(false);
  });
});
