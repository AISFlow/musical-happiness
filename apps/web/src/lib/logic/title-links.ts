/**
 * Links by title in a text (`[[Title]]`, `[[Title|shown]]`), as the server
 * reads them (crates/model/src/knowledge/linking.rs): a `[[…]]` whose inside
 * holds no bracket and no line break, not an embed (`![[…]]`), naming the
 * title before a `|`, `#` or `^`. Such a link waits for the page of its title
 * until one is made (`createPageFromStub`), and is then a reference to it.
 * And where a note's name stands in a text that does not link it.
 */

/** The longest title a link by title names, in characters (the server's). */
export const TITLE_LINK_MAX_CHARS = 200;

/**
 * What a suggestion's value is when it puts a waiting link, followed by the
 * title: made by what `[[` offers (features/card/body-references.ts) and read
 * by the editor (editor/reference.ts), so here, away from the editing library.
 */
export const STUB_VALUE_PREFIX = 'stub:';

/** A link by title of a text: the title it names, and where it stands, by UTF-16 units. */
export interface TitleLink {
  readonly title: string;
  readonly from: number;
  readonly to: number;
}

/** An identifier of the app (a lowercase UUID), which no title is. */
const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/** Every `[[…]]` of the text whose inside holds no bracket and no line break, the brackets included. */
export function bracketsIn(text: string): [number, number][] {
  const found: [number, number][] = [];
  let from = 0;
  for (;;) {
    const start = text.indexOf('[[', from);
    if (start === -1) return found;
    const inside = start + 2;
    const close = text.slice(inside).search(/[[\]\n]/);
    if (close === -1) return found;
    if (close > 0 && text.startsWith(']]', inside + close)) {
      found.push([start, inside + close + 2]);
      from = inside + close + 2;
    } else {
      from = start + 1;
    }
  }
}

/** The links by title of a text, in order. */
export function titleLinksIn(text: string): TitleLink[] {
  const links: TitleLink[] = [];
  for (const [from, to] of bracketsIn(text)) {
    if (text[from - 1] === '!') continue;
    const inner = text.slice(from + 2, to - 2);
    const title = (inner.split('|')[0] ?? '').split(/[\^#]/)[0]?.trim() ?? '';
    if (title !== '' && Array.from(title).length <= TITLE_LINK_MAX_CHARS && !ID.test(title)) {
      links.push({ title, from, to });
    }
  }
  return links;
}

/** How a title is the same as another: whatever the case of its letters. */
export function titleKey(title: string): string {
  return title.trim().toLowerCase();
}

const isWord = (char: string | undefined): boolean =>
  char !== undefined && /[A-Za-z0-9]/.test(char);

/**
 * Where `term` first stands in `text` outside a link by title: its ASCII
 * letters of either case and, where it begins or ends with an ASCII letter or
 * digit, not part of a longer word there.
 */
export function findMention(text: string, term: string): [number, number] | undefined {
  if (term === '') return undefined;
  const folded = text.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  const wanted = term.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  const held = bracketsIn(text);
  for (
    let start = folded.indexOf(wanted);
    start !== -1;
    start = folded.indexOf(wanted, start + 1)
  ) {
    const end = start + wanted.length;
    const bounded =
      (!isWord(term[0]) || !isWord(text[start - 1])) &&
      (!isWord(term[term.length - 1]) || !isWord(text[end]));
    if (bounded && !held.some(([from, to]) => start < to && end > from)) return [start, end];
  }
  return undefined;
}
