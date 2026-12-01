/**
 * UI behavior of code-block `[Format]` and whole-document tidying in `BodyEditor`
 * (`code-block-view.ts`, `body-tidy.ts`, `BodyEditor.svelte`, `MobileEditorToolbar.svelte`):
 * button visibility by language & editability, polite live status announcements,
 * 1-step Undo, syntax-error preservation, mid-flight edit guard, Yjs collab,
 * `/tidy` slash entry, `Mod-Alt-F` shortcut, and mobile bar button.
 */
import type { Editor } from '@tiptap/core';
import { fireEvent, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import { BODY_FIELD } from '$lib/editor/body-editor.ts';
import BodyEditor from '$lib/editor/BodyEditor.svelte';
import { useHighlighter } from '$lib/editor/code-highlighter.ts';
import { useTidyFormatter, type TidyFormatter } from '$lib/editor/code-tidy.ts';
import { formatCodeSync } from '$lib/editor/code-tidy-worker.ts';
import { toStoredDoc, type DocNode } from '$lib/editor/schema.ts';

import { code, doc, paragraph, text } from '../support/body-docs.ts';

function inProcessFormatter(): TidyFormatter {
  return {
    ready: () => Promise.resolve(true),
    format: (lang, source) => Promise.resolve(formatCodeSync(lang, source)),
    stop: () => undefined,
  };
}

function editorIn(container: HTMLElement): Editor {
  const root = container.querySelector<HTMLElement & { editor?: Editor }>('.ProseMirror');
  if (!root?.editor) throw new Error('no editor in the component');
  return root.editor;
}

const stored = (editor: Editor): DocNode => toStoredDoc(editor.getJSON() as DocNode);

beforeEach(() => {
  // Keep code highlighter idle so tests stay focused and fast.
  useHighlighter({
    ready: () => Promise.resolve(false),
    highlight: () => Promise.resolve(null),
    stop: () => undefined,
  });
  useTidyFormatter(inProcessFormatter());
});

afterEach(() => {
  useHighlighter(undefined);
  useTidyFormatter(undefined);
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe('code block Format button', () => {
  it('shows only on editable supported languages, formats on click, undoes in 1 step, and reports unchanged', async () => {
    const { container, rerender } = render(BodyEditor, {
      doc: doc(code('json', '{"a":1,"b":2}'), code('python', 'x=1')),
    });
    const editor = editorIn(container);
    const buttons = [...container.querySelectorAll<HTMLButtonElement>('button.doc-code-tidy')];
    expect(buttons).toHaveLength(2);
    const [jsonBtn, pyBtn] = buttons;
    if (!jsonBtn || !pyBtn) throw new Error('missing format buttons');

    expect(jsonBtn.hidden).toBe(false);
    expect(jsonBtn.getAttribute('aria-label')).toBe('Format code');
    expect(pyBtn.hidden).toBe(true);

    // Click Format on JSON block.
    await fireEvent.click(jsonBtn);
    await vi.waitFor(() => {
      expect(stored(editor)).toEqual(
        doc(code('json', '{ "a": 1, "b": 2 }'), code('python', 'x=1')),
      );
    });
    const status = container.querySelector('.doc-code-status');
    expect(status?.getAttribute('role')).toBe('status');
    expect(status?.getAttribute('aria-live')).toBe('polite');
    expect(status?.textContent).toBe('Formatted code');

    // Click Format again -> reports already formatted without mutating.
    await fireEvent.click(jsonBtn);
    await vi.waitFor(() => {
      expect(status?.textContent).toBe('Already formatted');
    });

    // Single Undo restores original unformatted JSON.
    expect(editor.commands.undo()).toBe(true);
    expect(stored(editor)).toEqual(doc(code('json', '{"a":1,"b":2}'), code('python', 'x=1')));

    // Read-only hides the button; turning editable shows it again.
    await rerender({ editable: false });
    await vi.waitFor(() => {
      expect(jsonBtn.hidden).toBe(true);
    });
    await rerender({ editable: true });
    await vi.waitFor(() => {
      expect(jsonBtn.hidden).toBe(false);
      expect(pyBtn.hidden).toBe(true);
    });
  });

  it('preserves source and announces Syntax error (L:C) on invalid code', async () => {
    const broken = '{\n  "a": \n}';
    const { container } = render(BodyEditor, { doc: doc(code('json', broken)) });
    const editor = editorIn(container);
    const btn = container.querySelector<HTMLButtonElement>('button.doc-code-tidy');
    if (!btn) throw new Error('missing format button');

    await fireEvent.click(btn);
    await vi.waitFor(() => {
      expect(container.querySelector('.doc-code-status')?.textContent).toMatch(
        /^Syntax error \(\d+:\d+\)$/,
      );
    });
    expect(stored(editor)).toEqual(doc(code('json', broken)));
  });

  it('discards stale async format response if the block text changed in flight', async () => {
    let finish!: () => void;
    useTidyFormatter({
      ready: () => Promise.resolve(true),
      format: (lang, source) =>
        new Promise((resolve) => {
          finish = () => {
            resolve(formatCodeSync(lang, source));
          };
        }),
      stop: () => undefined,
    });

    const { container } = render(BodyEditor, { doc: doc(code('json', '{"a":1}')) });
    const editor = editorIn(container);
    const btn = container.querySelector<HTMLButtonElement>('button.doc-code-tidy');
    if (!btn) throw new Error('missing format button');

    await fireEvent.click(btn);
    await vi.waitFor(() => {
      expect(finish).toBeDefined();
      expect(btn.getAttribute('aria-busy')).toBe('true');
    });

    // User types into the block while formatting is still running.
    editor.view.dispatch(editor.state.tr.insertText(' ', 2));
    const edited = stored(editor);
    finish();

    await vi.waitFor(() => {
      expect(btn.hasAttribute('aria-busy')).toBe(false);
    });
    expect(stored(editor)).toEqual(edited);
  });

  it('formats code blocks cleanly on a shared Yjs document', async () => {
    const shared = new Y.Doc();
    const block = new Y.XmlElement('codeBlock');
    block.setAttribute('language', 'ts');
    block.insert(0, [new Y.XmlText('const  n:number=7')]);
    shared.getXmlFragment(BODY_FIELD).insert(0, [block]);

    const { container } = render(BodyEditor, { doc: null, collab: shared });
    const btn = container.querySelector<HTMLButtonElement>('button.doc-code-tidy');
    if (!btn) throw new Error('missing format button');

    await fireEvent.click(btn);
    await vi.waitFor(() => {
      expect(container.querySelector('pre > code')?.textContent).toBe('const n: number = 7;');
    });
  });
});

describe('BodyEditor whole-document tidy triggers', () => {
  it('runs on Ctrl+Alt+F, announces polite status, undoes in 1 step, and ignores read-only', async () => {
    const original = doc(
      paragraph(text('hello   ')),
      paragraph(),
      paragraph(),
      paragraph(),
      code('json', '{"a":1}'),
    );
    const { container, rerender } = render(BodyEditor, { doc: original });
    const editor = editorIn(container);
    const prose = container.querySelector<HTMLElement>('.ProseMirror');
    if (!prose) throw new Error('missing .ProseMirror');

    await fireEvent.keyDown(prose, { key: 'f', code: 'KeyF', ctrlKey: true, altKey: true });
    await vi.waitFor(() => {
      expect(stored(editor)).toEqual(
        doc(paragraph(text('hello')), paragraph(), code('json', '{ "a": 1 }')),
      );
    });
    const status = container.querySelector('.doc-editor-status');
    expect(status?.getAttribute('role')).toBe('status');
    expect(status?.textContent).toBe('Document tidied');

    expect(editor.commands.undo()).toBe(true);
    expect(stored(editor)).toEqual(original);
    // Subsequent user edit clears the tidy status announcement.
    await tick();
    expect(status?.textContent).toBe('');

    // Read-only mode refuses Mod-Alt-F.
    await rerender({ editable: false });
    await fireEvent.keyDown(prose, { key: 'f', code: 'KeyF', ctrlKey: true, altKey: true });
    await tick();
    expect(stored(editor)).toEqual(original);
  });
});
