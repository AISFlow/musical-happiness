/** A template put in the body of an entry that is open (app/journal-page-tools.ts). */
import { Editor, Extension } from '@tiptap/core';
import { Plugin } from '@tiptap/pm/state';
import { afterEach, expect, it } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { toStoredDoc, type DocNode } from '$lib/editor/schema.ts';

import { EntryTemplates } from '../../../src/app/journal-page-tools.ts';
import { text } from '../../state/support.ts';

// The undo scrolls to the caret, which jsdom has no place for.
Range.prototype.getClientRects = () => document.createElement('i').getClientRects();
Range.prototype.getBoundingClientRect = () => new DOMRect();

const editors: Editor[] = [];
afterEach(() => {
  for (const made of editors.splice(0)) made.destroy();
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
  expect(await templates.add('e1', 'log')).toBe(true);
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
  expect(await reading.templates.add('e1', 'log')).toBe(false);
  expect(await suggesting.templates.add('e1', 'log')).toBe(false);
  expect(await other.templates.add('e2', 'log')).toBe(false);
  expect(await hidden.templates.add('e1', 'log')).toBe(false);
  for (const { editor } of [reading, suggesting, other, hidden]) {
    expect(blocks(editor)).toEqual(['paragraph']);
  }
});
