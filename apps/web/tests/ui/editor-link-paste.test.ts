/**
 * An address pasted into a body: over chosen text it becomes the link of
 * that text, in one step of the undo; at the caret it is a link of itself,
 * as before; and what is no address, or not one a link may open, is pasted.
 */
import { Editor } from '@tiptap/core';
import { AllSelection, NodeSelection } from '@tiptap/pm/state';
import { CellSelection } from '@tiptap/pm/tables';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions, type BodyExtensionOptions } from '$lib/editor/extensions.ts';
import { linkedAddress } from '$lib/editor/link-address.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';

import {
  cell,
  code,
  doc,
  header,
  image,
  lineBreak,
  link,
  math,
  mention,
  paragraph,
  row,
  table,
  text,
} from '../support/body-docs.ts';
import { chooseIn, pasteInto, typeInto } from '../support/editor-input.ts';

const ADDRESS = 'https://example.com/a?b=1#c';

const editors: Editor[] = [];
const create = (...content: DocNode[]): Editor => createWith({}, ...content);
function createWith(options: BodyExtensionOptions, ...content: DocNode[]): Editor {
  const made = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions(options),
    content: doc(...content),
  });
  editors.push(made);
  return made;
}
afterEach(() => {
  for (const made of editors.splice(0)) made.destroy();
});

const stored = (editor: Editor): DocNode => toStoredDoc(editor.getJSON() as DocNode);
const pasteText = (editor: Editor, value: string): void => {
  pasteInto(editor, { 'text/plain': value });
};

describe('an address pasted over chosen text', () => {
  const old = 'https://old.example/';
  const person = '0190a0a0-0000-7000-8000-000000000001';

  it('links the text to it and leaves the text and the choice', () => {
    const editor = create(paragraph(text('read the plan today')));
    chooseIn(editor, 6, 14);
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(
      doc(paragraph(text('read '), text('the plan', link(ADDRESS)), text(' today'))),
    );
    expect(editor.state.selection).toMatchObject({ from: 6, to: 14 });
    expect(validateDoc(stored(editor))).toEqual([]);
  });

  it('is one step of the undo, apart from what was typed just before', () => {
    const editor = create(paragraph());
    chooseIn(editor, 1);
    typeInto(editor, 'plan');
    chooseIn(editor, 1, 5);
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(doc(paragraph(text('plan', link(ADDRESS)))));
    editor.commands.undo();
    expect(stored(editor)).toEqual(doc(paragraph(text('plan'))));
    editor.commands.redo();
    expect(stored(editor)).toEqual(doc(paragraph(text('plan', link(ADDRESS)))));
  });

  it('keeps the other marks, and takes the place of another link', () => {
    const editor = create(
      paragraph(text('a', 'bold'), text('b', link('https://old.example/')), text('c')),
    );
    chooseIn(editor, 1, 4);
    pasteText(editor, `${ADDRESS}\n`);
    expect(stored(editor)).toEqual(
      doc(paragraph(text('a', link(ADDRESS), 'bold'), text('bc', link(ADDRESS)))),
    );
    // Pasted once more it changes nothing, and does not replace the text either.
    pasteText(editor, ADDRESS);
    expect(editor.getText()).toBe('abc');
  });

  it('goes by the text of the clipboard, not by the title a browser copies with it', () => {
    const editor = create(paragraph(text('the plan')));
    chooseIn(editor, 1, 9);
    pasteInto(editor, {
      'text/plain': ADDRESS,
      'text/html': `<a href="${ADDRESS}">A page's title</a>`,
    });
    expect(stored(editor)).toEqual(doc(paragraph(text('the plan', link(ADDRESS)))));
  });

  it('links the words around a person and code, and leaves both as they are', () => {
    const editor = create(
      paragraph(text('ask '), mention(person), text(' for'), text('x', 'code')),
    );
    chooseIn(editor, 1, editor.state.doc.content.size - 1);
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(
      doc(
        paragraph(
          text('ask ', link(ADDRESS)),
          mention(person),
          text(' for', link(ADDRESS)),
          text('x', 'code'),
        ),
      ),
    );
    expect(validateDoc(stored(editor))).toEqual([]);
  });

  it('is text in code: a block of it, and a mark of it', () => {
    const block = create(code('ts', 'const a = 1;'));
    chooseIn(block, 7, 8);
    pasteText(block, ADDRESS);
    expect(stored(block)).toEqual(doc(code('ts', `const ${ADDRESS} = 1;`)));

    const mark = create(paragraph(text('run it', 'code')));
    chooseIn(mark, 1, 4);
    pasteText(mark, ADDRESS);
    expect(stored(mark)).toEqual(doc(paragraph(text(`${ADDRESS} it`, 'code'))));
  });

  it('replaces chosen text that is an address itself', () => {
    const editor = create(paragraph(text(old, link(old))));
    chooseIn(editor, 1, old.length + 1);
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(doc(paragraph(text(ADDRESS, link(ADDRESS)))));
  });

  it.each<[string, DocNode[], DocNode[]]>([
    ['a formula', [text(old), math('x')], [text(old, link(ADDRESS)), math('x')]],
    ['a person', [mention(person), text(old)], [mention(person), text(old, link(ADDRESS))]],
    [
      'code',
      [text(old, link(old)), text('x', 'code')],
      [text(old, link(ADDRESS)), text('x', 'code')],
    ],
    [
      'another line',
      [text(old), lineBreak(), text('b')],
      [text(old, link(ADDRESS)), lineBreak(), text('b', link(ADDRESS))],
    ],
  ])('takes nothing away that is chosen with an address: %s', (_kind, before, after) => {
    const editor = create(paragraph(...before));
    chooseIn(editor, 1, editor.state.doc.content.size - 1);
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(doc(paragraph(...after)));
    expect(validateDoc(stored(editor))).toEqual([]);
  });

  it('links all text of a body chosen whole (Ctrl+A), and leaves the rest of it', () => {
    const file = '01930000-0000-7000-8000-00000000f001';
    const editor = create(
      paragraph(text('one')),
      image(file, 'a'),
      code('ts', 'const a = 1;'),
      paragraph(text(old), mention(person)),
    );
    editor.view.dispatch(editor.state.tr.setSelection(new AllSelection(editor.state.doc)));
    pasteText(editor, ADDRESS);
    const linked = doc(
      paragraph(text('one', link(ADDRESS))),
      image(file, 'a'),
      code('ts', 'const a = 1;'),
      paragraph(text(old, link(ADDRESS)), mention(person)),
    );
    expect(stored(editor)).toEqual(linked);
    editor.commands.undo();
    expect(JSON.stringify(stored(editor))).not.toContain(ADDRESS);
  });

  it('replaces the address a body chosen whole is, once and with its link', () => {
    const editor = create(paragraph(text(old, link(old))));
    editor.view.dispatch(editor.state.tr.setSelection(new AllSelection(editor.state.doc)));
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(doc(paragraph(text(ADDRESS, link(ADDRESS)))));
  });

  it('links the text of the cells chosen in a table, and of no other', () => {
    const cells = (href?: string): DocNode => {
      const words = (value: string): DocNode =>
        paragraph(href === undefined ? text(value) : text(value, link(href)));
      return table(
        row(header({}, words('a')), header({}, paragraph(text('b')))),
        row(cell({}, words(old)), cell({}, paragraph(text('d')))),
      );
    };
    const editor = create(cells());
    const places: number[] = [];
    editor.state.doc.descendants((node, pos) => {
      if (['tableHeader', 'tableCell'].includes(node.type.name)) places.push(pos);
    });
    const [first = 0, , third = 0] = places;
    const column = CellSelection.create(editor.state.doc, first, third);
    editor.view.dispatch(editor.state.tr.setSelection(column));
    pasteText(editor, ADDRESS);
    expect(stored(editor)).toEqual(doc(cells(ADDRESS)));
    expect(editor.state.selection).toBeInstanceOf(CellSelection);
  });

  it('goes in the place of a single person chosen, as any paste does', () => {
    const editor = create(paragraph(text('ask '), mention(person)));
    editor.view.dispatch(editor.state.tr.setSelection(NodeSelection.create(editor.state.doc, 5)));
    pasteText(editor, ADDRESS);
    expect(editor.getText()).toBe(`ask ${ADDRESS}`);
    expect(validateDoc(stored(editor))).toEqual([]);
  });

  it('links while suggesting too, and leaves what replaces an address to the suggestion', () => {
    const onRefused = vi.fn();
    const suggest = {
      getMode: () => 'suggest' as const,
      getAuthorId: () => '01930000-0000-7000-8000-00000000c001',
      onRefused,
    };
    const words = createWith({ suggest }, paragraph(text('the plan')));
    chooseIn(words, 1, 9);
    pasteText(words, ADDRESS);
    expect(stored(words)).toEqual(doc(paragraph(text('the plan', link(ADDRESS)))));

    const address = createWith({ suggest }, paragraph(text(old)));
    chooseIn(address, 1, old.length + 1);
    pasteText(address, ADDRESS);
    expect(address.getText()).toContain(old);
    expect(address.getText()).toContain(ADDRESS);
    expect(JSON.stringify(stored(address))).toContain('suggestionDelete');
    expect(onRefused).not.toHaveBeenCalled();
  });

  it.each([
    ['a script', 'javascript:alert(1)'],
    ['a script, its scheme broken up', 'java\tscript:alert(1)'],
    ['data', 'data:text/html,<b>x</b>'],
    ['a file of the disk', 'file:///etc/passwd'],
    ['a scheme a link may not have', 'ftp://files.example.com/a.zip'],
    ["a file's name", 'README.md'],
    ['words around an address', `see ${ADDRESS}`],
    ['two addresses', `${ADDRESS} ${ADDRESS}`],
  ])('replaces the text with %s, and links the text to nothing', (_kind, value) => {
    const editor = create(paragraph(text('the plan')));
    chooseIn(editor, 1, 9);
    pasteText(editor, value);
    expect(editor.getText()).not.toContain('plan');
    expect(validateDoc(stored(editor))).toEqual([]);
    expect(JSON.stringify(stored(editor))).not.toMatch(/"href":"(?!https:)/);
  });
});

describe('an address pasted at the caret', () => {
  it.each([
    ['with its scheme', ADDRESS, ADDRESS],
    ['a bare domain', 'example.com', 'https://example.com'],
  ])('%s is a link of itself', (_kind, value, href) => {
    const editor = create(paragraph(text('see  now')));
    chooseIn(editor, 5);
    pasteText(editor, value);
    expect(stored(editor)).toEqual(
      doc(paragraph(text('see '), text(value, link(href)), text(' now'))),
    );
  });

  it.each([
    ['pasted', pasteText],
    [
      'typed, a space after it',
      (editor: Editor, value: string) => editor.commands.insertContent(`${value} `),
    ],
  ])('is a link up to the 2,048 letters one may have with its scheme: %s', (_way, put) => {
    for (const [letters, linked] of [
      [2048, true],
      [2049, false],
    ] as const) {
      const domain = `${'a'.repeat(letters - 'https://.com'.length)}.com`;
      const editor = create(paragraph(text('see ')));
      chooseIn(editor, 5);
      put(editor, domain);
      expect(editor.getText()).toContain(domain);
      const [href] = /"href":"[^"]*"/.exec(JSON.stringify(stored(editor))) ?? [];
      expect(href, String(letters)).toBe(linked ? `"href":"https://${domain}"` : undefined);
      expect(validateDoc(stored(editor))).toEqual([]);
    }
  });
});

describe('the address a text is', () => {
  it.each([
    'http://localhost:3000/x',
    'https://ko.wikipedia.org/wiki/한국어',
    'https://en.wikipedia.org/wiki/A_(b)',
    'mailto:somebody@example.com',
  ])('%s', (value) => {
    expect(linkedAddress(` ${value}\n`)).toBe(value);
  });

  it.each([
    '',
    'https://',
    'https://[',
    'https:///x',
    'ftp://example.com',
    '//example.com',
    'mailto:',
  ])('none: %j', (value) => {
    expect(linkedAddress(value)).toBeUndefined();
  });
});
