/**
 * The HTML tags written in Markdown, read as CommonMark reads an open tag and
 * a closing one: a name of ASCII letters, digits and `-` that starts with a
 * letter, in any case, then, for an open tag, its attributes up to the `>`
 * that no quoted value holds. Toggles are written so (`<details>`,
 * `<summary>`); the Markdown around them is left to what reads it.
 */

/** A tag: its name in lower case, whether it closes, and where it ends (past its `>`). */
export interface HtmlTag {
  readonly name: string;
  readonly closing: boolean;
  readonly end: number;
}

const isLetter = (char = ''): boolean =>
  (char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z');
const isNameChar = (char = ''): boolean =>
  isLetter(char) || (char >= '0' && char <= '9') || char === '-';
const isSpace = (char = ''): boolean => char !== '' && char.trim() === '';

/** Where the attributes of an open tag that start at `at` end: at its `>`, or the end of `text`. */
function attributesEnd(text: string, at: number): number {
  let [quote, last] = ['', ''];
  for (let end = at; end < text.length; end += 1) {
    const char = text.charAt(end);
    if (quote !== '') {
      if (char === quote) [quote, last] = ['', char];
    } else if (char === '>') {
      return end;
    } else if ((char === '"' || char === "'") && last === '=') {
      quote = char;
    } else if (!isSpace(char)) {
      last = char;
    }
  }
  return text.length;
}

/** The tag `text` has at `at` (its `<`); undefined for none. */
export function tagAt(text: string, at: number): HtmlTag | undefined {
  if (text[at] !== '<') return undefined;
  const closing = text[at + 1] === '/';
  const start = at + (closing ? 2 : 1);
  if (!isLetter(text[start])) return undefined;
  let end = start + 1;
  while (isNameChar(text[end])) end += 1;
  const name = text.slice(start, end).toLowerCase();
  if (closing) while (isSpace(text[end])) end += 1;
  else if (isSpace(text[end])) end = attributesEnd(text, end);
  return text[end] === '>' ? { name, closing, end: end + 1 } : undefined;
}

/** The tag `name` (an open one, or a closing one) at `at`; undefined for any other. */
export function tagNamedAt(
  text: string,
  at: number,
  name: string,
  closing = false,
): HtmlTag | undefined {
  const tag = tagAt(text, at);
  return tag?.name === name && tag.closing === closing ? tag : undefined;
}

/** The tags of `text`, each with where its `<` is. */
export function* tagsIn(text: string): Generator<HtmlTag & { start: number }> {
  for (let start = text.indexOf('<'); start >= 0; start = text.indexOf('<', start + 1)) {
    const tag = tagAt(text, start);
    if (tag) yield { ...tag, start };
  }
}

/** Whether a backslash of its own escapes the character at `at`: an odd number of them before it. */
export function isEscaped(text: string, at: number): boolean {
  let slashes = 0;
  for (let before = at - 1; before >= 0 && text[before] === '\\'; before -= 1) slashes += 1;
  return slashes % 2 === 1;
}

/** The first `</name>` of `text` from `from` that no backslash of its own escapes: where it starts and ends. */
export function closedAfter(
  text: string,
  from: number,
  name: string,
): { start: number; end: number } | undefined {
  for (let start = text.indexOf('<', from); start >= 0; start = text.indexOf('<', start + 1)) {
    const tag = isEscaped(text, start) ? undefined : tagNamedAt(text, start, name, true);
    if (tag) return { start, end: tag.end };
  }
  return undefined;
}

/** Where a line's own text starts: past at most three spaces, as a block of HTML may be indented. */
function indentOf(line: string): number {
  let at = 0;
  while (at < 3 && line[at] === ' ') at += 1;
  return at;
}

/** Whether a line of Markdown opens a toggle (`<details>`, at most three spaces in). */
export const opensDetailsLine = (line: string): boolean =>
  tagNamedAt(line, indentOf(line), 'details') !== undefined;

/** Whether a line of Markdown is a toggle's `</details>` and nothing after it, at most three spaces in. */
export const closesDetailsLine = (line: string): boolean =>
  tagNamedAt(line, indentOf(line), 'details', true)?.end === line.length;
