/**
 * Where the words a reader looks for stand in a name, for the filters of a
 * wiki and of the knowledge graph: whatever the case of the letters and
 * however they are composed (a name typed on a Mac may hold a Hangul
 * syllable as its letters). A match is given as pieces of text, for a screen
 * to draw each as text.
 */

/** A piece of a text, and whether it is what was looked for. */
export interface TextPart {
  /** Where it begins in the text: what tells the pieces of one text apart. */
  readonly at: number;
  readonly text: string;
  readonly matched: boolean;
}

/** A text as two are compared: composed alike, letter by letter without its case. */
export function foldText(text: string): string {
  return Array.from(text.normalize('NFC'), (letter) => letter.toLowerCase()).join('');
}

/** Whether `text` has `query` in it; every text has an empty one. */
export function hasText(text: string, query: string): boolean {
  return foldText(text).includes(foldText(query.trim()));
}

/** `text` in pieces, each place that is `query` a piece of its own; whole for an empty query. */
export function matchParts(text: string, query: string): TextPart[] {
  const shown = text.normalize('NFC');
  const wanted = foldText(query.trim());
  // A letter may be longer without its case (`İ`): which letter each unit of the folded text is of.
  const letters: { from: number; to: number }[] = [];
  let folded = '';
  let read = 0;
  for (const letter of shown) {
    const place = { from: read, to: read + letter.length };
    read = place.to;
    const low = letter.toLowerCase();
    folded += low;
    letters.push(...Array.from({ length: low.length }, () => place));
  }
  const parts: TextPart[] = [];
  const add = (from: number, to: number, matched: boolean): void => {
    if (to > from) parts.push({ at: from, text: shown.slice(from, to), matched });
  };
  let done = 0;
  let found = wanted === '' ? -1 : folded.indexOf(wanted);
  while (found !== -1) {
    const from = Math.max(done, letters[found]?.from ?? done);
    const to = letters[found + wanted.length - 1]?.to ?? from;
    add(done, from, false);
    add(from, to, true);
    done = Math.max(done, to);
    found = folded.indexOf(wanted, found + wanted.length);
  }
  add(done, shown.length, false);
  return parts;
}
