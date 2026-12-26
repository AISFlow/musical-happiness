/**
 * A text a card holds as Markdown shows it, on one line: for the table of a
 * view (table-export.ts) and the list of its schedule (view-schedule.ts).
 *
 * Anyone who may write on a board writes these texts, and whoever copies them
 * pastes them somewhere else: what Markdown would read as a mark, a link, a
 * picture or HTML is escaped, so that a title says there what it says here. An
 * address written out is left as it is: many places make a link of it, which
 * goes where it says.
 */

/** Every way a text breaks its line; a cell of a table and an item of a list have one line. */
const LINE_BREAK = /\r\n?|[\n\v\f\u0085\u2028\u2029]/;
/** What Markdown reads as a mark wherever it stands in a line, a cell's edge (`|`) with it. */
const MARKS = /[\\`*[\]~$<|]|&(?=#?\w+;)/g;
/** An underscore is a mark only at the edge of a word: `snake_case` is left as it is. */
const EDGE_UNDERSCORE = /(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu;

/** `text` with its marks escaped and its lines, but for the empty ones, joined by `lineBreak`. */
export function markdownText(text: string, lineBreak: '<br>' | ' '): string {
  return text
    .split(LINE_BREAK)
    .map((line) => line.trim())
    .filter((line) => line !== '')
    .map((line) => line.replace(MARKS, '\\$&').replace(EDGE_UNDERSCORE, '\\_'))
    .join(lineBreak);
}
