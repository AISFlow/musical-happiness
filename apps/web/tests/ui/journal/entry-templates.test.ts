/** A template put in the body of an entry that is open (app/journal-page-tools.ts), and who is offered it. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { Editor, Extension } from '@tiptap/core';
import { Plugin } from '@tiptap/pm/state';
import { afterEach, expect, it, onTestFinished, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { toStoredDoc, type DocNode } from '$lib/editor/schema.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';
import { suggestingIn } from '$lib/state/suggesting.svelte.ts';

import { EntryTemplates } from '../../../src/app/journal-page-tools.ts';
import JournalPage from '../../../src/app/JournalPage.svelte';
import type { Router } from '../../../src/app/router.svelte.ts';
import { setup, text } from '../../state/support.ts';

import { deferred } from './support.ts';

// The undo scrolls to the caret, which jsdom has no place for.
Range.prototype.getClientRects = () => document.createElement('i').getClientRects();
Range.prototype.getBoundingClientRect = () => new DOMRect();

const E1 = { entryId: 'e1', isClosed: false, removed: undefined };
const editors: Editor[] = [];
afterEach(() => {
  for (const made of editors.splice(0)) made.destroy();
  cleanup();
  vi.restoreAllMocks();
});

function held(content: DocNode, editable = true, extensions: Extension[] = []) {
  const element = document.body.appendChild(document.createElement('div'));
  const editor = new Editor({
    element,
    extensions: [...bodyExtensions(), ...extensions],
    content,
    editable,
  });
  editors.push(editor);
  const templates = new EntryTemplates();
  templates.hold('e1', editor);
  return { editor, templates };
}
const blocks = (editor: Editor): string[] =>
  (toStoredDoc(editor.getJSON() as DocNode).content ?? []).map((node) => node.type);

const PARAGRAPH: DocNode = { type: 'paragraph' };
const LOG = ['paragraph', 'bulletList', 'bulletList', 'taskList'].flatMap((it) => ['heading', it]);

it.each<[string, DocNode, string[]]>([
  ['an empty body', { type: 'doc', content: [PARAGRAPH] }, LOG],
  ['a text, below a rule', text('Bands'), ['paragraph', 'horizontalRule', ...LOG]],
  [
    'a text with an empty line at its end',
    { type: 'doc', content: [...(text('Bands').content ?? []), PARAGRAPH] },
    ['paragraph', 'horizontalRule', ...LOG],
  ],
])('goes in %s, the caret in its first blank, and out again in one undo', async (_, doc, after) => {
  const { editor, templates } = held(doc);
  const before = editor.getJSON();
  expect(await templates.add(E1, 'log')).toBe(true);
  expect(blocks(editor)).toEqual(after);
  const { $from } = editor.state.selection;
  expect($from.parent.type.name).toBe('paragraph');
  expect($from.index(0)).toBe(after.indexOf('heading') + 1);
  editor.commands.undo();
  expect(editor.getJSON()).toEqual(before);
});

// As the plugin of suggested edits refuses a rule, which no suggestion can hold.
const refusing = Extension.create({
  addProseMirrorPlugins: () => [new Plugin({ filterTransaction: (tr) => !tr.docChanged })],
});

it('says that it did not go in a body that takes no change, is another entry’s or is not seen', async () => {
  const reading = held(text('Bands'), false);
  const suggesting = held(text('Bands'), true, [refusing]);
  const other = held(text('Bands'));
  const hidden = held(text('Bands'));
  hidden.editor.view.dom.parentElement?.toggleAttribute('hidden', true);
  expect(await reading.templates.add(E1, 'log')).toBe(false);
  expect(await suggesting.templates.add(E1, 'log')).toBe(false);
  expect(await other.templates.add({ ...E1, entryId: 'e2' }, 'log')).toBe(false);
  expect(await hidden.templates.add(E1, 'log')).toBe(false);
  for (const { editor } of [reading, suggesting, other, hidden]) {
    expect(blocks(editor)).toEqual(['paragraph']);
  }
});

it('does not go in a body that is suggested in, though that is empty and gets no rule', async () => {
  const { editor, templates } = held({ type: 'doc', content: [PARAGRAPH] });
  onTestFinished(() => {
    suggestingIn.clear();
  });
  suggestingIn.add('e1');
  expect(await templates.add(E1, 'log')).toBe(false);
  expect(blocks(editor)).toEqual(['paragraph']);
});

it('joins first where a first write does, and goes in once the body opens, unless it was left', async () => {
  const { editor, templates } = held(text('Bands'), false);
  const entry = { ...E1 };
  const join = vi.fn(() => {
    setTimeout(() => {
      editor.setEditable(true);
    }, 20);
    return Promise.resolve();
  });
  expect(await templates.add(entry, 'log', join)).toBe(true);
  expect(join).toHaveBeenCalledOnce();
  const written = blocks(editor);
  editor.setEditable(false);
  const leave = () => {
    entry.isClosed = true;
    editor.setEditable(true);
    return Promise.resolve();
  };
  expect(await templates.add(entry, 'log', leave)).toBe(false);
  expect(blocks(editor)).toEqual(written);
});

/** The page of a journal with one entry open, for who may edit it, may not, or joins by writing. */
async function page(who: 'editor' | 'reader' | 'joiner') {
  const { other, workspace, world } = setup();
  await workspace.load();
  const api = await (who === 'joiner' ? other : workspace.backend).journals?.();
  if (!api) throw new Error('expected journals api');
  const { id: journalId } = await api.createJournal(world.workspace.id, {
    title: 'Bench log',
    visibility: 'open',
  });
  const { id: entryId } = await api.createEntry(journalId, { title: 'Gel run' });
  if (who !== 'joiner') {
    vi.spyOn(JournalStore.prototype, 'canEdit', 'get').mockReturnValue(who === 'editor');
  }
  const route = { kind: 'journal', workspaceId: world.workspace.id, journalId, entryId };
  const pages = { route, href: () => '#', go: vi.fn(), openJournalEntry: vi.fn() };
  const router = pages as unknown as Router;
  render(JournalPage, { workspace, router });
  await screen.findByTestId('journal-entry-revisions');
  return { workspace };
}

it('is not offered to who may only read', async () => {
  await page('reader');
  expect(screen.queryByTestId('journal-template-open')).toBeNull();
});

it('goes in once however often it is asked for, and says so when it did not', async () => {
  await page('editor');
  const answer = deferred<boolean>();
  const add = vi.spyOn(EntryTemplates.prototype, 'add').mockReturnValue(answer.promise);
  const opener = screen.getByRole('button', { name: 'Add a template' });
  await fireEvent.click(opener);
  await fireEvent.click(await screen.findByRole('button', { name: /Daily research log/ }));
  await waitFor(() => {
    expect(add).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });
  await fireEvent.click(opener);
  expect(screen.queryByRole('dialog')).toBeNull();
  // Not disabled: the focus is on it, and would be lost.
  expect(opener).toHaveAttribute('aria-disabled', 'true');
  expect(opener).toBeEnabled();
  answer.resolve(false);
  expect(await screen.findByText(/The template wasn't added/)).toBeVisible();
  expect(opener).not.toHaveAttribute('aria-disabled');
});

it('stops where joining is refused, and says why', async () => {
  const { workspace } = await page('joiner');
  const refusal = new BackendError(409);
  vi.spyOn(workspace.backend, 'joinContainer').mockRejectedValue(refusal);
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  await fireEvent.click(screen.getByRole('button', { name: 'Add a template' }));
  await fireEvent.click(await screen.findByRole('button', { name: /Daily research log/ }));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('save', refusal);
  });
  expect(screen.queryByText(/The template wasn't added/)).toBeNull();
});

it('says so when what puts it in fails', async () => {
  const { workspace } = await page('editor');
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  const error = new Error('no such module');
  vi.spyOn(EntryTemplates.prototype, 'add').mockRejectedValue(error);
  await fireEvent.click(screen.getByRole('button', { name: 'Add a template' }));
  await fireEvent.click(await screen.findByRole('button', { name: /Daily research log/ }));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('save', error);
  });
});
