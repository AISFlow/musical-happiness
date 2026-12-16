/**
 * What a reading of Markdown into a document changed or lost (`markdown.ts`), by
 * kind, so that a conversion can be judged by numbers.
 */
import type { DocNode } from './schema.ts';

/** What was changed or lost, by kind, with the number of times. */
export type ConversionNotes = Record<string, number>;

export interface Conversion {
  content: DocNode[];
  notes: ConversionNotes;
}

/**
 * The kinds of note, and what each means for the reader of the result:
 *
 * - `html-as-text`: HTML in the text is shown as the characters it is, never
 *   run or drawn.
 * - `heading-level-clamped`: a heading of level 4 to 6 became level 3.
 * - `table`: a table past 200 rows or 20 columns, or one in a quote or a
 *   list entry (a table stands only in the document itself), became one
 *   paragraph per row, its cells' text between ` | `.
 * - `table-alignment-dropped`: a table kept its cells and lost how their
 *   text is aligned; a document has no alignment.
 * - `image-by-address`: an image given by address became a link with the
 *   image's description as its text; documents only show uploaded files.
 * - `link-dropped`: a link with a scheme that is not allowed kept its text
 *   and lost its target.
 * - `link-title-dropped`: the tooltip of a link is not kept.
 * - `marks-dropped-in-code`: inline code cannot also be bold, a link, etc.
 * - `mixed-task-list`: a list mixing tasks and plain entries became a plain
 *   list; the boxes are written out as `[ ]` and `[x]`.
 * - `ordered-task-list`: a numbered task list lost its numbers.
 * - `code-language-dropped`: the language of a code block was not a plain tag.
 * - `toggle`: a toggle (`<details>`) in a quote, a list entry or a callout,
 *   where none stands, became its summary's line and then what it hides; one
 *   in 28 others (`MAX_TOGGLES`) became the lines it is written in, as text.
 * - `callout`: a GitHub alert (`> [!NOTE]`) in a quote, a list entry or a
 *   callout became a quote of what it says.
 * - `columns`: a row of columns (`:::columns`) in a quote, a list entry, a
 *   toggle or another column, or of fewer than two or more than three
 *   columns, became the blocks of its columns one after another.
 */
export const NOTE_KINDS = [
  'html-as-text',
  'heading-level-clamped',
  'table',
  'table-alignment-dropped',
  'image-by-address',
  'link-dropped',
  'link-title-dropped',
  'marks-dropped-in-code',
  'mixed-task-list',
  'ordered-task-list',
  'code-language-dropped',
  'toggle',
  'callout',
  'columns',
] as const;

export type NoteKind = (typeof NOTE_KINDS)[number];

/** Adds the counts of `more` into `total`. */
export function addNotes(total: ConversionNotes, more: ConversionNotes): void {
  for (const [kind, count] of Object.entries(more)) total[kind] = (total[kind] ?? 0) + count;
}
