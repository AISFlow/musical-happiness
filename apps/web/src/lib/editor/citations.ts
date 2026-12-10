/**
 * Inline citations, `[@kim2026attention]`, `[@a; @b]` and `[@a, p. 3]`, as the
 * server reads them (`fvoci_model::paper::inline_citation`): both pass the
 * shared vectors (`contracts/citation-vectors.json`). The grammar is strict, so
 * that ordinary text never reads as a citation: a `[` not after an odd run of
 * `\` (an even run escapes itself), items
 * split by `;`, a `]`, no other bracket between; an item is `@`, a key and
 * optionally `,` and a locator. Offsets are the string's own (UTF-16) indexes.
 *
 * Which item a key names is the server's to say, for the reader
 * (`resolveCitekeys`): nothing here guesses it.
 */

/** The most items one group cites. */
export const MAX_GROUP_ITEMS = 20;
/** The most characters of a locator (`p. 3`). */
export const MAX_LOCATOR_CHARS = 100;
/** The most characters of a key. */
export const CITEKEY_MAX_CHARS = 100;
/** The most distinct keys of one body that are read. */
export const MAX_BODY_CITEKEYS = 200;
/** The attribute of a citation drawn as a place of its own (citation-keys.ts). */
export const CITATION_ATTRIBUTE = 'data-citation';
/**
 * Set on the document's root while the citations' previews are drawn
 * (app/CitationPreviews.svelte): only then is a citation of a body only read a button,
 * as only then does a key open anything.
 */
export const PREVIEWS_ATTRIBUTE = 'data-citation-previews';
/** Told on the document as the previews come and go: the bodies draw their citations again. */
export const PREVIEWS_EVENT = 'fvoci:citation-previews';

/** One cited item: its key and, if given, its locator. */
export interface CiteItem {
  readonly key: string;
  readonly locator?: string;
}

/** One `[...]` group: where it is in its text, and what it cites. */
export interface CitationGroup {
  readonly start: number;
  readonly end: number;
  readonly items: readonly CiteItem[];
}

const KEY = /^[A-Za-z0-9_](?:[A-Za-z0-9_:.+-]*[A-Za-z0-9_])?$/;
const EDGE_SPACE = /^\p{White_Space}+|\p{White_Space}+$/gu;
const NOT_IN_LOCATOR = /[@[\]\p{Cc}]/u;

/** Whether `text` is a citation key as the server takes one. */
export function isCitekey(text: string): boolean {
  return text.length <= CITEKEY_MAX_CHARS && KEY.test(text);
}

const trimmed = (text: string): string => text.replace(EDGE_SPACE, '');

function isLocator(text: string): boolean {
  return text !== '' && Array.from(text).length <= MAX_LOCATOR_CHARS && !NOT_IN_LOCATOR.test(text);
}

function parseItem(part: string): CiteItem | undefined {
  const written = trimmed(part);
  if (!written.startsWith('@')) return undefined;
  const rest = written.slice(1);
  const comma = rest.indexOf(',');
  const key = comma === -1 ? rest : rest.slice(0, comma);
  if (!isCitekey(key)) return undefined;
  if (comma === -1) return { key };
  const locator = trimmed(rest.slice(comma + 1));
  return isLocator(locator) ? { key, locator } : undefined;
}

function parseItems(inner: string): CiteItem[] | undefined {
  const parts = inner.split(';');
  if (parts.length > MAX_GROUP_ITEMS) return undefined;
  const items: CiteItem[] = [];
  for (const part of parts) {
    const item = parseItem(part);
    if (!item) return undefined;
    items.push(item);
  }
  return items;
}

/** The citation groups of `text`, in order and not overlapping, read in linear time. */
export function findCitations(text: string): CitationGroup[] {
  const found: CitationGroup[] = [];
  let from = 0;
  for (;;) {
    const start = text.indexOf('[', from);
    if (start === -1) break;
    from = start + 1;
    // After an odd run of backslashes the `[` is escaped; each run is read once, as a `[` ends it.
    let backslashes = 0;
    while (text[start - 1 - backslashes] === '\\') backslashes += 1;
    if (backslashes % 2 === 1) continue;
    const close = text.indexOf(']', start + 1);
    if (close === -1) break;
    const inner = text.slice(start + 1, close);
    // Every `[` before the last one inside closes at the same `]`: go on from the last.
    const last = inner.lastIndexOf('[');
    if (last !== -1) {
      from = start + 1 + last;
      continue;
    }
    const items = parseItems(inner);
    if (items) {
      found.push({ start, end: close + 1, items });
      from = close + 1;
    }
  }
  return found;
}

/** The group of `text` the offset `at` lies in, if any. */
export function citationAt(text: string, at: number): CitationGroup | undefined {
  return findCitations(text).find((group) => group.start <= at && at < group.end);
}

interface DocNode {
  readonly type?: string;
  readonly text?: string;
  readonly marks?: readonly { readonly type?: string }[];
  readonly content?: readonly DocNode[];
}

const TEXT_BLOCKS = new Set(['paragraph', 'heading', 'detailsSummary']);

function readable(node: DocNode): string | undefined {
  if (node.type !== 'text' || typeof node.text !== 'string') return undefined;
  if (node.marks?.some((mark) => mark.type === 'code')) return undefined;
  return node.text;
}

/**
 * The runs of text of a body a citation may lie in, in order: each paragraph's,
 * heading's and summary's text, cut at code, a formula, a mention, a reference
 * or a line break. Walked with a stack of its own: a document of any depth costs
 * no recursion.
 */
export function textSegments(document: DocNode): string[] {
  const segments: string[] = [];
  const stack: DocNode[] = [document];
  for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
    const children = node.content;
    if (!children) continue;
    if (node.type !== undefined && TEXT_BLOCKS.has(node.type)) {
      let run = '';
      for (const child of children) {
        const text = readable(child);
        if (text === undefined) {
          if (run !== '') segments.push(run);
          run = '';
        } else {
          run += text;
        }
      }
      if (run !== '') segments.push(run);
    } else if (node.type !== 'codeBlock') {
      for (const child of children.toReversed()) stack.push(child);
    }
  }
  return segments;
}

/** The keys a body cites, each once in any case (its first spelling), in order. */
export function citedKeys(document: DocNode): string[] {
  const keys: string[] = [];
  const seen = new Set<string>();
  for (const segment of textSegments(document)) {
    for (const group of findCitations(segment)) {
      for (const item of group.items) {
        if (keys.length === MAX_BODY_CITEKEYS) return keys;
        const fold = item.key.toLowerCase();
        if (!seen.has(fold)) {
          seen.add(fold);
          keys.push(item.key);
        }
      }
    }
  }
  return keys;
}
