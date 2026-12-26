/**
 * What a text says of a note, and the references put in the place of it: each
 * mention of the note's name in a body, with the words around it, and the
 * body with a reference to the note where a mention stood.
 *
 * A mention is found as the server finds one (`findMention`, title-links.ts),
 * in the text a reader reads on: never in a code block, in inline code or in
 * a link. A link by title that waits for the note (`[[Title]]`) is one too.
 * Not each is safe to replace. One is left as it is where it is a part of a
 * longer name (`Plan_v2`, `Café` for `Caf`), or in text a comment or a
 * suggestion is about, which goes with the text.
 */
import type { BodyNode } from './body-nodes.ts';
import { findMention, titleKey, titleLinksIn } from './title-links.ts';

/** The words around something a body names, on one line; cut ones end in an ellipsis. */
export interface TextContext {
  readonly before: string;
  readonly matched: string;
  readonly after: string;
}

export interface BodyMention {
  /** The block of text it stands in. */
  readonly block: BodyNode;
  /** Where in the text of that block, by UTF-16 units; what is no text counts one. */
  readonly from: number;
  readonly to: number;
  /** A link by title that waits for the note. */
  readonly waiting: boolean;
  /** Whether a reference may take its place, nothing else of the text changed. */
  readonly safe: boolean;
  readonly context: TextContext;
}

/** The most mentions read in one body, and so the most made references at once. */
export const MENTIONS_MAX = 100;
/** The letters shown on either side of what is named. */
const CONTEXT_LETTERS = 60;
/** What is left of a word where the words are cut; a longer one, or a text without spaces, is cut in it. */
const CUT_START = /^\S{1,20}\s/;
const CUT_END = /\s\S{1,20}$/;
/** Stands for what is no text among text (an image, a formula, a reference). */
const OBJECT = '\uFFFC';

/** Marks whose text no name is read in. */
const CLOSED_MARKS: ReadonlySet<string> = new Set(['code', 'link']);
/** Marks that are about their very text: a comment's place, a change suggested. */
const ANCHOR_MARKS: ReadonlySet<string> = new Set([
  'inlineComment',
  'suggestionInsert',
  'suggestionDelete',
]);

/** A letter, digit or mark of a word written with spaces around it, or what joins an identifier. */
const WORD_START = /^[\p{Script=Latin}\p{N}\p{M}_]/u;
const WORD_END = /[\p{Script=Latin}\p{N}\p{M}_]$/u;

const isText = (node: BodyNode): boolean => node.type === 'text';
const isMarked = (node: BodyNode, marks: ReadonlySet<string>): boolean =>
  (node.marks ?? []).some((mark) => marks.has(mark.type));

/** An inline node as text, each of its units one: a line break ends a line, an object is one unit. */
function unitsOf(node: BodyNode): string {
  if (isText(node)) return node.text ?? '';
  return node.type === 'hardBreak' ? '\n' : OBJECT;
}

/** Calls `see` with each block of the body whose own content is inline, but no code block. */
function eachTextBlock(node: BodyNode, see: (block: BodyNode, content: BodyNode[]) => void): void {
  if (node.type === 'codeBlock' || !node.content) return;
  if (node.content.some((child) => isText(child) || child.type === 'reference')) {
    see(node, node.content);
    return;
  }
  for (const child of node.content) eachTextBlock(child, see);
}

const oneLine = (text: string): string => text.replaceAll(OBJECT, '…').replace(/\s+/g, ' ');

/** The words of `text` around `[from, to)`. */
function contextOf(text: string, from: number, to: number): TextContext {
  // Twice the letters in units: a letter is two of them at most.
  const before = Array.from(text.slice(Math.max(0, from - CONTEXT_LETTERS * 2), from));
  const after = Array.from(text.slice(to, to + CONTEXT_LETTERS * 2));
  const [kept, rest] = [before.slice(-CONTEXT_LETTERS), after.slice(0, CONTEXT_LETTERS)];
  const cutBefore = kept.join('').length < from;
  const cutAfter = rest.join('').length < text.length - to;
  const [left, right] = [oneLine(kept.join('')), oneLine(rest.join(''))];
  return {
    before: cutBefore ? `…${left.replace(CUT_START, '').trimStart()}` : left.trimStart(),
    matched: oneLine(text.slice(from, to)),
    after: cutAfter ? `${right.replace(CUT_END, '').trimEnd()}…` : right.trimEnd(),
  };
}

/** Whether `[from, to)` is a name of its own in `text`, no part of a longer word or identifier. */
function isWhole(text: string, from: number, to: number): boolean {
  const name = text.slice(from, to);
  const joinedBefore =
    WORD_START.test(name) && WORD_END.test(text.slice(Math.max(0, from - 2), from));
  const joinedAfter = WORD_END.test(name) && WORD_START.test(text.slice(to, to + 2));
  return !joinedBefore && !joinedAfter;
}

/** Where `term` stands in `open`, in order: its links by title, and its mentions. */
function placesOf(open: string, term: string, limit: number): [number, number, boolean][] {
  const wanted = titleKey(term);
  const places = titleLinksIn(open)
    .filter((link) => titleKey(link.title) === wanted)
    .slice(0, limit)
    .map((link): [number, number, boolean] => [link.from, link.to, true]);
  for (let read = 0, left = limit; left > 0; left -= 1) {
    const found = findMention(open.slice(read), term);
    if (!found) break;
    places.push([read + found[0], read + found[1], false]);
    read += found[1];
  }
  return places.sort((a, b) => a[0] - b[0]).slice(0, limit);
}

/** The mentions of `name` in the body, in its order, `MENTIONS_MAX` at most. */
export function mentionsIn(body: BodyNode | null, name: string): BodyMention[] {
  const term = name.trim();
  const found: BodyMention[] = [];
  if (!body || term === '' || term.includes(OBJECT)) return found;
  eachTextBlock(body, (block, content) => {
    if (found.length >= MENTIONS_MAX) return;
    let shown = '';
    let open = '';
    const anchored: [number, number][] = [];
    for (const node of content) {
      const units = unitsOf(node);
      if (isMarked(node, ANCHOR_MARKS)) anchored.push([shown.length, shown.length + units.length]);
      shown += units;
      open += isMarked(node, CLOSED_MARKS) ? OBJECT.repeat(units.length) : units;
    }
    for (const [from, to, waiting] of placesOf(open, term, MENTIONS_MAX - found.length)) {
      const safe =
        (waiting || isWhole(shown, from, to)) &&
        !anchored.some(([start, end]) => from < end && to > start);
      found.push({ block, from, to, waiting, safe, context: contextOf(shown, from, to) });
    }
  });
  return found;
}

/**
 * Whether what the server makes a reference of, asked to link one mention
 * (`linkUnlinkedMention`), is safe to replace: every link by title that waits
 * for the note, or, where none does, the first mention.
 */
export function serverLinksSafely(mentions: readonly BodyMention[]): boolean {
  const waiting = mentions.filter((mention) => mention.waiting);
  const replaced = waiting.length > 0 ? waiting : mentions.slice(0, 1);
  return replaced.length > 0 && replaced.every((mention) => mention.safe);
}

/** The inline content with a reference to `id` in the place of each of `spans`, which are in order. */
function withReferences(
  content: readonly BodyNode[],
  spans: readonly BodyMention[],
  id: string,
): BodyNode[] {
  const written: BodyNode[] = [];
  let read = 0;
  for (const node of content) {
    const [start, end] = [read, read + unitsOf(node).length];
    read = end;
    const touched = isText(node) ? spans.filter(({ from, to }) => from < end && to > start) : [];
    if (touched.length === 0) {
      written.push(node);
      continue;
    }
    const text = node.text ?? '';
    // What is left of a text keeps its marks.
    const keep = (from: number, to: number): void => {
      if (to > from) written.push({ ...node, text: text.slice(from - start, to - start) });
    };
    let kept = start;
    for (const { from, to } of touched) {
      keep(kept, from);
      // A mention over several texts (a part of it bold) is one reference, where it begins.
      if (from >= start) written.push({ type: 'reference', attrs: { id } });
      kept = Math.min(to, end);
    }
    keep(kept, end);
  }
  return written;
}

/**
 * The body with a reference to the note `id` in the place of the first
 * mention of `name` that is safe to replace, or of all of them, and how many
 * that was; the body itself where there is none. Nothing else of it changes.
 */
export function linkMentions<Body extends BodyNode>(
  body: Body,
  name: string,
  id: string,
  which: 'first' | 'all',
): { body: Body; linked: number } {
  const safe = mentionsIn(body, name).filter((mention) => mention.safe);
  const chosen = which === 'first' ? safe.slice(0, 1) : safe;
  if (chosen.length === 0) return { body, linked: 0 };
  const byBlock = new Map<BodyNode, BodyMention[]>();
  for (const mention of chosen) {
    const spans = byBlock.get(mention.block);
    if (spans) spans.push(mention);
    else byBlock.set(mention.block, [mention]);
  }
  const write = <Node extends BodyNode>(node: Node): Node => {
    if (!node.content) return node;
    const spans = byBlock.get(node);
    const content = spans ? withReferences(node.content, spans, id) : node.content.map(write);
    return { ...node, content };
  };
  return { body: write(body), linked: chosen.length };
}

/** How a body names a note: the words around each reference to it, and whether it shows it whole. */
export interface NamedIn {
  /** `matched` is empty: a reference has no text, and shows what the note is called now. */
  readonly contexts: readonly TextContext[];
  readonly embedded: boolean;
}

/** The references to the note `id` in the body. */
export function referencesIn(body: BodyNode | null, id: string): NamedIn {
  const contexts: TextContext[] = [];
  let embedded = false;
  const embeds = (node: BodyNode): boolean =>
    (node.type === 'transclusion' && node.attrs?.id === id) || (node.content ?? []).some(embeds);
  if (body) {
    embedded = embeds(body);
    eachTextBlock(body, (_block, content) => {
      const text = content.map(unitsOf).join('');
      let read = 0;
      for (const node of content) {
        const [from, to] = [read, read + unitsOf(node).length];
        read = to;
        if (node.type !== 'reference' || node.attrs?.id !== id) continue;
        if (contexts.length < MENTIONS_MAX) {
          contexts.push({ ...contextOf(text, from, to), matched: '' });
        }
      }
    });
  }
  return { contexts, embedded };
}
