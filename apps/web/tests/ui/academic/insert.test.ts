/**
 * What the studio puts into a shared body (insert.ts): measured as the room
 * would be sent it, and refused near the room's limit before anything
 * changes; a step of the shared undo of its own, apart from what is typed
 * just before and after; and put where `insertContentAt` put it, the caret
 * after it.
 */
import { Editor } from '@tiptap/core';
import { Fragment } from '@tiptap/pm/model';
import { TextSelection } from '@tiptap/pm/state';
import { afterEach, describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import { BODY_FIELD } from '$lib/editor/body-editor.ts';
import { CheckedCollaboration } from '$lib/editor/content-check.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { readMarkdown } from '$lib/editor/markdown-paste.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { tableMarkdown } from '$lib/features/academic/export/markdown.ts';
import {
  BODY_UPDATE_BYTES,
  fitsInBody,
  insertBlocks,
  insertText,
  updateBytesOf,
} from '$lib/features/academic/insert.ts';
import { cell, type AcademicTable } from '$lib/features/academic/table/model.ts';
import { ROOM_LIMITS } from '$lib/logic/doc-room-waits.ts';

const editors: Editor[] = [];

afterEach(() => {
  for (const made of editors.splice(0)) made.destroy();
});

const line = (text?: string): DocNode =>
  text ? { type: 'paragraph', content: [{ type: 'text', text }] } : { type: 'paragraph' };

/**
 * An editor of a shared body "Before / (empty) / After", the caret on the
 * empty line, and the sizes of the updates it sends; its client's id is
 * `client` when given, random (one to five bytes in an update) otherwise.
 */
function shared(client?: number): { editor: Editor; updates: number[] } {
  const doc = new Y.Doc();
  if (client !== undefined) doc.clientID = client;
  const editor = new Editor({
    element: document.createElement('div'),
    extensions: [
      CheckedCollaboration.configure({ document: doc, field: BODY_FIELD }),
      ...bodyExtensions({ history: false }),
    ],
  });
  editors.push(editor);
  editor.commands.setContent({ type: 'doc', content: [line('Before'), line(), line('After')] });
  editor.commands.setTextSelection(9);
  const updates: number[] = [];
  doc.on('update', (update: Uint8Array) => updates.push(update.length));
  return { editor, updates };
}

/** A descriptive table of `variables` rows as the studio writes one: a name, N and seven statistics. */
function descriptive(variables: number): AcademicTable {
  const statistics = ['N', 'Mean', 'SD', 'Min', 'P25', 'Median', 'P75', 'Max'];
  return {
    caption: 'Table 1. Descriptive statistics',
    head: [[cell('Variable'), ...statistics.map((name) => cell(name))]],
    body: Array.from({ length: variables }, (_, row) => [
      cell(`variable_${row}`),
      cell('40'),
      ...Array.from({ length: 7 }, (__, at) => cell((row * 1.2345 - at * 0.731).toFixed(3))),
    ]),
    align: Array.from({ length: 9 }, (_, at) => (at === 0 ? 'left' : 'center')),
    notes: ['Winsorized at the 1st and 99th percentiles.'],
  };
}

const blocksOf = (table: AcademicTable): DocNode[] => readMarkdown(tableMarkdown(table)).content;

describe('what the studio puts into a shared body', () => {
  it('is measured as its room is sent it, at most, whatever the length of the client id', () => {
    for (const variables of [10, 30]) {
      // Ids of one, two, three, four and five bytes.
      for (const client of [1, 0x3fff, 0x1f_ffff, 0xfff_ffff, 0xffff_ffff]) {
        const { editor, updates } = shared(client);
        const content = blocksOf(descriptive(variables));
        const measured = updateBytesOf(editor.schema, content);
        expect(insertBlocks(editor, content)).toBe('inserted');
        expect(updates).toHaveLength(1);
        // The empty line it replaces is all the change adds.
        expect(updates[0], `${variables} variables, client ${client}`).toBeLessThanOrEqual(
          measured + 64,
        );
        // Measured with the longest id, it is the update itself.
        if (client === 0xffff_ffff) expect(updates[0]).toBeGreaterThan(measured - 64);
      }
    }
  });

  it('takes the largest table under the bound, and the room takes it', () => {
    let variables = 1;
    const schema = shared().editor.schema;
    while (updateBytesOf(schema, blocksOf(descriptive(variables + 1))) <= BODY_UPDATE_BYTES) {
      variables += 1;
    }
    const { editor, updates } = shared();
    expect(insertBlocks(editor, blocksOf(descriptive(variables)))).toBe('inserted');
    expect(updates[0]).toBeLessThanOrEqual(ROOM_LIMITS.updateBytes);
    expect(variables).toBeGreaterThan(40);
  });

  it('refuses a table inside the grid that the room would take back, before anything changes', () => {
    for (const variables of [90, 120]) {
      const table = descriptive(variables);
      expect(fitsInBody(table)).toBe(true);
      const { editor, updates } = shared();
      const before = editor.getJSON();
      expect(insertBlocks(editor, blocksOf(table))).toBe('too-large');
      expect(updates).toEqual([]);
      expect(editor.getJSON()).toEqual(before);
    }
    const { editor } = shared();
    expect(insertText(editor, 'x'.repeat(ROOM_LIMITS.updateBytes))).toBe('too-large');
  });

  it('is a step of the shared undo of its own, apart from typing just before and after', () => {
    const { editor } = shared();
    const type = (text: string) => {
      editor.view.dispatch(editor.state.tr.insertText(text));
    };
    type('x');
    expect(insertBlocks(editor, blocksOf(descriptive(2)))).toBe('inserted');
    type('y');
    expect(editor.getText()).toContain('variable_1');
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).not.toContain('y');
    expect(editor.getText()).toContain('variable_1');
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).not.toContain('variable_1');
    expect(editor.getText()).toContain('x');
    // A citation as well.
    expect(insertText(editor, '(Kim, 2025)')).toBe('inserted');
    type('.');
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).toContain('(Kim, 2025)');
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).not.toContain('Kim');
    expect(editor.getText()).toContain('x');
  });
});

describe('where it goes', () => {
  /** An editor of "Before / (empty) / After" without a shared document, the caret at `position`. */
  function local(position: number): Editor {
    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions(),
      content: { type: 'doc', content: [line('Before'), line(), line('After')] },
    });
    editors.push(editor);
    editor.view.dispatch(
      editor.state.tr.setSelection(TextSelection.create(editor.state.doc, position)),
    );
    return editor;
  }

  it('is where insertContentAt put it, the caret after it: on an empty line, in a line, at its start or end', () => {
    const content = blocksOf(descriptive(2));
    // The empty line, inside "Before", at the start of "After", at its end.
    for (const position of [9, 4, 11, 16]) {
      const ours = local(position);
      const theirs = local(position);
      expect(insertBlocks(ours, content)).toBe('inserted');
      const { $from, to } = theirs.state.selection;
      const empty = $from.parent.isTextblock && $from.parent.content.size === 0;
      const range = empty ? { from: $from.before(), to: $from.after() } : { from: to, to };
      const fragment = Fragment.fromArray(content.map((node) => theirs.schema.nodeFromJSON(node)));
      theirs.chain().insertContentAt(range, fragment).run();
      expect(ours.getJSON(), `at ${position}`).toEqual(theirs.getJSON());
      expect(ours.state.selection.from, `at ${position}`).toBe(theirs.state.selection.from);
    }
  });
});
