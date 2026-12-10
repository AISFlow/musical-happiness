/**
 * 제안 mode against the blocks of body versions 9 and 10: a bookmark, a synced block and
 * an action button are blocks of no text, which take no suggestion mark; a row of columns
 * and a column are containers whose structure takes none either. Taking one out or
 * putting one in while suggesting is refused, and said, never applied unseen by a
 * reviewer; the text inside a column is still tracked. A page's cover is no node of the
 * body at all: it is the page's appearance, which 제안 mode does not reach.
 */
import { Editor } from '@tiptap/core';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { NodeSelection, TextSelection } from '@tiptap/pm/state';
import { afterEach, describe, expect, it } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { NODE_SPECS, validateDoc } from '$lib/editor/schema.ts';
import {
  acceptAllSuggestions,
  listSuggestions,
  rejectAllSuggestions,
} from '$lib/editor/suggestion-marks.ts';

const ALICE = '01930000-0000-7000-8000-00000000c001';
const SOURCE = '01930000-0000-7000-8000-00000000f003';

let editor: Editor | undefined;
/** How often the editor said that an edit was not taken while suggesting. */
let refused = 0;

afterEach(() => {
  editor?.destroy();
  editor = undefined;
  refused = 0;
  document.body.replaceChildren();
});

const line = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });
const column = (...blocks: object[]) => ({ type: 'columnItem', content: blocks });
const columns = (...items: object[]) => ({ type: 'columnList', content: items });

const BOOKMARK = {
  type: 'bookmarkCard',
  attrs: { url: 'https://example.com/a', domain: 'example.com', title: 'An example' },
};
const SYNCED = { type: 'syncedBlock', attrs: { id: SOURCE } };
const BUTTON = {
  type: 'actionButton',
  attrs: {
    label: 'Add notes',
    actionsJson: JSON.stringify([
      { type: 'insert_blocks', placement: 'below', markdown: '## {{today}}' },
    ]),
  },
};

function suggesting(content: object[]): Editor {
  let id = 0;
  const host = document.createElement('div');
  document.body.append(host);
  editor = new Editor({
    element: host,
    content: { type: 'doc', content },
    extensions: bodyExtensions({
      suggest: {
        getMode: () => 'suggest',
        getAuthorId: () => ALICE,
        newId: () => `01930000-0000-7000-8000-00000000d${String(++id).padStart(3, '0')}`,
        nowIso: () => '2026-12-10T00:00:00.000Z',
        onRefused: () => {
          refused += 1;
        },
      },
    }),
  });
  return editor;
}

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
  expect(acceptAllSuggestions(ed.state.tr)).toBe(false);
  expect(rejectAllSuggestions(ed.state.tr)).toBe(false);
}

describe('a block of version 9 or 10, while suggesting', () => {
  it.each([
    ['a bookmark', BOOKMARK],
    ['a synced block', SYNCED],
    ['an action button', BUTTON],
    ['a row of columns', columns(column(line('left')), column(line('right')))],
  ])('%s chosen and deleted stays, and that is said', (_kind, block) => {
    const ed = suggesting([line('before'), block, line('after')]);
    const was = ed.state.doc;
    const { pos, node } = find(ed, block.type);
    ed.view.dispatch(ed.state.tr.setSelection(NodeSelection.create(ed.state.doc, pos)));
    ed.view.dispatch(ed.state.tr.delete(pos, pos + node.nodeSize));
    leftAsItWas(ed, was);
  });

  it.each([
    ['a bookmark', BOOKMARK],
    ['a synced block', SYNCED],
    ['an action button', BUTTON],
    ['a row of columns', columns(column(line('left')), column(line('right')))],
  ])('%s put in is not, and that is said', (_kind, block) => {
    const ed = suggesting([line('before'), line('after')]);
    const was = ed.state.doc;
    ed.view.dispatch(
      ed.state.tr.insert(find(ed, 'paragraph').node.nodeSize, ed.schema.nodeFromJSON(block)),
    );
    leftAsItWas(ed, was);
  });

  it('a paragraph made into columns from the slash menu is not', () => {
    const ed = suggesting([line('Hello')]);
    ed.view.dispatch(ed.state.tr.setSelection(TextSelection.create(ed.state.doc, 6)));
    const was = ed.state.doc;
    ed.commands.setColumns(2);
    leftAsItWas(ed, was);
  });

  it('a column added to a row or taken from it is not', () => {
    const row = columns(column(line('one')), column(line('two')), column(line('three')));
    const ed = suggesting([row]);
    const was = ed.state.doc;
    const at = { listPos: find(ed, 'columnList').pos, itemIndex: 2 };
    ed.commands.removeColumn(at);
    leftAsItWas(ed, was);
    refused = 0;
    ed.destroy();
    const two = suggesting([columns(column(line('one')), column(line('two')))]);
    const before = two.state.doc;
    two.commands.addColumn({ listPos: find(two, 'columnList').pos });
    leftAsItWas(two, before);
  });

  it('a row unwrapped back into its blocks is not', () => {
    const ed = suggesting([columns(column(line('one')), column(line('two')))]);
    const was = ed.state.doc;
    ed.commands.unwrapColumns({ listPos: find(ed, 'columnList').pos });
    leftAsItWas(ed, was);
  });

  it('the text inside a column is still suggested', () => {
    const ed = suggesting([columns(column(line('left')), column(line('right')))]);
    const { pos } = find(ed, 'paragraph');
    ed.view.dispatch(ed.state.tr.setSelection(TextSelection.create(ed.state.doc, pos + 5)));
    ed.view.dispatch(ed.state.tr.insertText('!'));
    expect(refused).toBe(0);
    expect(listSuggestions(ed.state.doc)).toHaveLength(1);
    const tr = ed.state.tr;
    acceptAllSuggestions(tr);
    expect(tr.doc.textContent).toBe('left!right');
  });
});

describe('a page’s cover, while suggesting', () => {
  it('is no block of the body, so no edit of the body puts one in or takes one out', () => {
    expect(Object.keys(NODE_SPECS)).not.toContain('cover');
    const covered = { type: 'doc', content: [{ type: 'cover', attrs: {} }, line('before')] };
    expect(validateDoc(covered)).not.toEqual([]);
    const ed = suggesting([line('before')]);
    expect(ed.schema.nodes.cover).toBeUndefined();
  });
});
