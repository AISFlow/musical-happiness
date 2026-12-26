/**
 * Text as the Markdown report writes it: what somebody typed read to the
 * letter by whatever renders it, and tables of such text. This names no
 * message on purpose: the check of the messages (tools/i18n/keys.ts) takes the
 * backtick of the pattern for the start of a template, and would miss the
 * messages named after it.
 */

/** What Markdown reads as markup or an entity, and what of an address GitHub makes a link of alone. */
const MARKUP = /[\\`*_{}[\]<>#|~&@]|:(?=\/\/)|(?<=www)\./gi;

/** `text` on one line, as Markdown shows it to the letter: in a cell of a table or in a heading. */
export function literal(text: string): string {
  return text
    .split(/[\r\n]+/)
    .map((line) => line.trim())
    .filter(Boolean)
    .join(' ')
    .replace(MARKUP, (mark) => `\\${mark}`);
}

/** A Markdown table; the columns `numeric` names are aligned to the right. */
export function markdownTable(
  headers: readonly string[],
  rows: readonly (readonly string[])[],
  numeric: readonly number[] = [],
): string {
  const line = (cells: readonly string[]): string => `| ${cells.map(literal).join(' | ')} |`;
  const rule = headers.map((_, at) => (numeric.includes(at) ? '---:' : '---'));
  return [line(headers), `| ${rule.join(' | ')} |`, ...rows.map(line)].join('\n');
}
