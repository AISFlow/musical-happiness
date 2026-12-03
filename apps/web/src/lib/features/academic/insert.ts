/**
 * What the studio puts into the body it was opened from: Markdown blocks
 * (a table, its notes, a reference list) at the caret, in place of the line
 * when the line is empty (as after `/`), and a citation as text at the
 * caret. Each is one step of the editor's undo, typed by the reader: in a
 * shared body it goes to the others as typing does.
 */
import type { Editor } from '@tiptap/core';
import { closeHistory } from '@tiptap/pm/history';
import { Fragment } from '@tiptap/pm/model';

import { readMarkdown } from '$lib/editor/markdown-paste.ts';
import { MAX_TABLE_COLUMNS, MAX_TABLE_ROWS } from '$lib/editor/table-grid.ts';

import { widthOf, type AcademicTable } from './table/model.ts';

/** The most rows and columns a table in a body holds (table-grid.ts). */
export const BODY_TABLE_LIMITS = { rows: MAX_TABLE_ROWS, columns: MAX_TABLE_COLUMNS } as const;

/**
 * Whether a body's table holds `table`: Markdown joins its header rows into
 * one. A larger one would be read as paragraphs of cells, not as a table.
 */
export const fitsInBody = (table: AcademicTable): boolean =>
  1 + table.body.length <= MAX_TABLE_ROWS && widthOf(table) <= MAX_TABLE_COLUMNS;

/** Whether the body takes a change now. */
export const canWrite = (editor: Editor | undefined): editor is Editor =>
  editor !== undefined && !editor.isDestroyed && editor.isEditable;

/** Runs `change` as one step of the editor's undo. */
function asOneStep(editor: Editor, change: () => boolean): boolean {
  const { view } = editor;
  view.dispatch(closeHistory(view.state.tr));
  const done = change();
  if (done) view.dispatch(closeHistory(view.state.tr));
  return done;
}

/** Puts `markdown` at the caret, replacing the caret's line when it is empty; false when it cannot. */
export function insertMarkdown(editor: Editor | undefined, markdown: string): boolean {
  if (!canWrite(editor)) return false;
  const { content } = readMarkdown(markdown);
  if (content.length === 0) return false;
  const fragment = Fragment.fromArray(content.map((node) => editor.schema.nodeFromJSON(node)));
  const { $from, to } = editor.state.selection;
  const emptyLine = $from.depth > 0 && $from.parent.isTextblock && $from.parent.content.size === 0;
  const range = emptyLine ? { from: $from.before(), to: $from.after() } : { from: to, to };
  return asOneStep(editor, () => editor.chain().insertContentAt(range, fragment).run());
}

/** Puts `text` at the caret, as typed; false when it cannot. */
export function insertText(editor: Editor | undefined, text: string): boolean {
  if (!canWrite(editor) || text === '') return false;
  const { from, to } = editor.state.selection;
  return asOneStep(editor, () =>
    editor.chain().insertContentAt({ from, to }, { type: 'text', text }).run(),
  );
}
