/**
 * What the studio puts into the body it was opened from: blocks (a table,
 * its notes, a reference list) at the caret, in place of the line when the
 * line is empty (as after `/`), and a citation as text at the caret. Each is
 * a step of the body's undo of its own, in a shared body too, where Yjs
 * keeps the history (`dispatchIsolatedHistory`): nothing typed just before
 * or after is undone with it. It is typed by the reader, and goes to the
 * others as typing does.
 *
 * A shared body's room takes no single change over `ROOM_LIMITS.updateBytes`
 * (64 KiB): a larger one would be made, sent, and taken back. So what is put
 * in is measured first as the room would be sent it, and refused when it
 * comes near that, as a table too large for the body's grid is.
 */
import { selectionToInsertionEnd, type Editor } from '@tiptap/core';
import { Fragment, type Schema } from '@tiptap/pm/model';
import type { EditorState, Transaction } from '@tiptap/pm/state';
import { prosemirrorJSONToYXmlFragment } from '@tiptap/y-tiptap';
import { createSubscriber } from 'svelte/reactivity';
import * as Y from 'yjs';

import { dispatchIsolatedHistory } from '$lib/editor/body-tidy.ts';
import { readMarkdown } from '$lib/editor/markdown-paste.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { MAX_TABLE_COLUMNS, MAX_TABLE_ROWS } from '$lib/editor/table-grid.ts';
import { ROOM_LIMITS } from '$lib/logic/doc-room-waits.ts';

import { widthOf, type AcademicTable } from './table/model.ts';

/** The most rows and columns a table in a body holds (table-grid.ts). */
export const BODY_TABLE_LIMITS = { rows: MAX_TABLE_ROWS, columns: MAX_TABLE_COLUMNS } as const;

/**
 * The most bytes what the studio puts in may take, measured as `updateBytesOf`
 * does: the room's limit, less a margin for what the change itself adds
 * (where it goes in the document, the line it replaces).
 */
export const BODY_UPDATE_BYTES = ROOM_LIMITS.updateBytes - 8 * 1024;

/** What came of putting something into the body. */
export type Inserted = 'inserted' | 'too-large' | 'not-writable';

/**
 * Whether a body's table holds `table`: Markdown joins its header rows into
 * one. A larger one would be read as paragraphs of cells, not as a table.
 */
export const fitsInBody = (table: AcademicTable): boolean =>
  1 + table.body.length <= MAX_TABLE_ROWS && widthOf(table) <= MAX_TABLE_COLUMNS;

/** Whether the body takes a change now. */
export const canWrite = (editor: Editor | undefined): editor is Editor =>
  editor !== undefined && !editor.isDestroyed && editor.isEditable;

/** The subscriber of each editor `canWriteNow` has read. */
const followed = new WeakMap<Editor, () => void>();

/**
 * `canWrite`, read again in an effect or the template whenever the editor
 * takes a change, is updated, or is destroyed (a room joined again makes a
 * new one).
 */
export function canWriteNow(editor: Editor | undefined): editor is Editor {
  if (editor) {
    let subscribe = followed.get(editor);
    if (!subscribe) {
      subscribe = createSubscriber((update) => {
        const events = ['transaction', 'update', 'destroy'] as const;
        for (const event of events) editor.on(event, update);
        return () => {
          for (const event of events) editor.off(event, update);
        };
      });
      followed.set(editor, subscribe);
    }
    subscribe();
  }
  return canWrite(editor);
}

/** The largest id a Y document's client has: written into every part of an update, at its longest. */
const LONGEST_CLIENT = 0xffff_ffff;

/**
 * The bytes `content` (blocks of a body) takes as one change to a shared
 * body: what its room is sent, at most. Each part of an update names its
 * client in as many bytes as the client's random id needs (one to five), so
 * it is measured with the longest id.
 */
export function updateBytesOf(schema: Schema, content: readonly DocNode[]): number {
  const doc = new Y.Doc();
  doc.clientID = LONGEST_CLIENT;
  try {
    const body = { type: 'doc', content: [...content] };
    prosemirrorJSONToYXmlFragment(schema, body, doc.getXmlFragment('body'));
    return Y.encodeStateAsUpdate(doc).length;
  } finally {
    doc.destroy();
  }
}

/**
 * The change that puts `fragment` at the caret: in place of the caret's line
 * when it is empty, above it when the caret starts a line with text (as
 * `insertContentAt` puts blocks), and the caret after what went in.
 */
function blocksAt(state: EditorState, fragment: Fragment): Transaction {
  const { $from, to } = state.selection;
  const emptyLine = $from.depth > 0 && $from.parent.isTextblock && $from.parent.content.size === 0;
  let from = emptyLine ? $from.before() : to;
  const end = emptyLine ? $from.after() : to;
  const $to = state.doc.resolve(to);
  if (
    !emptyLine &&
    $to.parentOffset === 0 &&
    $to.parent.isTextblock &&
    $to.parent.content.size > 0
  ) {
    from = Math.max(0, to - 1);
  }
  const tr = state.tr.replaceWith(from, end, fragment);
  selectionToInsertionEnd(tr, tr.steps.length - 1, -1);
  return tr;
}

/** Puts `content` (blocks of a body) at the caret, replacing the caret's line when it is empty. */
export function insertBlocks(editor: Editor | undefined, content: readonly DocNode[]): Inserted {
  if (!canWrite(editor) || content.length === 0) return 'not-writable';
  if (updateBytesOf(editor.schema, content) > BODY_UPDATE_BYTES) return 'too-large';
  const fragment = Fragment.fromArray(content.map((node) => editor.schema.nodeFromJSON(node)));
  const done = dispatchIsolatedHistory(editor.view, (state) => blocksAt(state, fragment));
  return done ? 'inserted' : 'not-writable';
}

/** Puts the blocks `markdown` stands for at the caret, as `insertBlocks` does. */
export const insertMarkdown = (editor: Editor | undefined, markdown: string): Inserted =>
  insertBlocks(editor, readMarkdown(markdown).content);

/** Puts `text` at the caret, as typed. */
export function insertText(editor: Editor | undefined, text: string): Inserted {
  if (!canWrite(editor) || text === '') return 'not-writable';
  const line: DocNode = { type: 'paragraph', content: [{ type: 'text', text }] };
  if (updateBytesOf(editor.schema, [line]) > BODY_UPDATE_BYTES) return 'too-large';
  const done = dispatchIsolatedHistory(editor.view, (state) => {
    const { from, to } = state.selection;
    const tr = state.tr.insertText(text, from, to);
    selectionToInsertionEnd(tr, tr.steps.length - 1, -1);
    return tr;
  });
  return done ? 'inserted' : 'not-writable';
}
