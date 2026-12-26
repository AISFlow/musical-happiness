/**
 * What a text says of a note, and the references put in the place of it: each
 * mention of the note's name in a body, with the words around it, and the
 * body with a reference to the note where a mention stood.
 *
 * A mention is found as the server finds one (`findMention`, title-links.ts),
 * in a text that reads on (`Run`): never in a code block, and never in or over
 * inline code, a link or what is no text. A link by title that waits for the
 * note (`[[Title]]`) is one too. Not each is safe to replace. One is left as
 * it is where it is a part of a longer name (`Plan_v2`, `ASP.NET` for `.NET`),
 * of a file's name or of an address (`plan.ts`, `src/plan`), or in text a
 * comment or a suggestion is about, which goes with the text.
 */
import type { BodyNode } from './body-nodes.ts';
import { bracketsIn, findMention, titleKey, titleLinksIn } from './title-links.ts';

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

/** Marks whose text no name is read in: what is before it and what is after it are two runs. */
const CLOSED_MARKS: ReadonlySet<string> = new Set(['code', 'link']);
/**
 * Marks that are about their very text: a comment's place, a change suggested. The server
 * reads on over them, so a name in such text is found here too, and is not safe.
 */
const ANCHOR_MARKS: ReadonlySet<string> = new Set([
  'inlineComment',
  'suggestionInsert',
  'suggestionDelete',
]);

/** A letter, digit or mark of a word in any script, or what joins an identifier. */
const WORD_START = /^[\p{L}\p{N}\p{M}_]/u;
const WORD_END = /[\p{L}\p{N}\p{M}_]$/u;

/** A sign that is a part of the name before it: `C++`, `F#`. */
const NAME_SIGN = /^[+#]/;

/** How far on either side of a name it is looked for what the name is a part of, by units. */
const TOKEN_UNITS = 2000;
/** What no file's name and no address goes on over. */
const TOKEN_GAP = /[^\p{L}\p{N}\p{M}_\-.~:/\\@#?=&%+]+/u;
/** What makes a file's name or an address of what stands before a name, and after it. */
const PATH_BEFORE = /[/\\@]|(?:^|[^.])\.(?=$|[\p{L}\p{N}_])/u;
const PATH_AFTER = /[/\\@]|(?:^|[^.])\.(?=[\p{L}\p{N}_])/u;

/**
 * A Korean particle written on to a name, up to where the word ends: `을`, `에서는`. Not `도` by
 * itself, which ends as many nouns as it follows (`경기도`, `만족도`).
 */
const PARTICLE =
  /^(?:[은는이가을를과와의만]|(?:에|에서|에게|으로|로|부터|까지|처럼|보다)[은는도만의]?)(?![\p{L}\p{N}\p{M}_])/u;
/** The particles that follow a syllable that ends in a consonant, and those that follow none such. */
const AFTER_CONSONANT = /^(?:[은이을과]|으로)/;
const AFTER_VOWEL = /^[는가를와]/;
/** Those that also end nouns: after one syllable they make another word (`회의`, `결과`, `도로`). */
const ENDS_NOUNS = /^[이가과와의만로]/;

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

/** Whether what follows `name` in its word is a Korean particle that may follow it. */
function takesParticle(name: string, after: string): boolean {
  if (!PARTICLE.test(after)) return false;
  const syllable = /[가-힣]$/.exec(name)?.[0];
  // How a name in other letters is said is not known.
  if (syllable === undefined) return true;
  if (syllable === name && ENDS_NOUNS.test(after)) return false;
  // The consonant a syllable ends in, of the 28 there are: none is the first, `ㄹ` the ninth.
  const final = (syllable.charCodeAt(0) - 0xac00) % 28;
  if (after.startsWith('로')) return final === 0 || final === 8;
  return !(final === 0 ? AFTER_CONSONANT : AFTER_VOWEL).test(after);
}

/** Whether `[from, to)` is a name of its own in `text`, no part of a longer word, file name or address. */
function isWhole(text: string, from: number, to: number): boolean {
  const name = text.slice(from, to);
  const before = text.slice(Math.max(0, from - TOKEN_UNITS), from);
  const after = text.slice(to, to + TOKEN_UNITS);
  // Whatever sign the name itself begins or ends with: `.NET` in `ASP.NET`, `C++` in `C++11`.
  if (WORD_END.test(before) || NAME_SIGN.test(after)) return false;
  if (WORD_START.test(after) && !takesParticle(name, after)) return false;
  return (
    !PATH_BEFORE.test(before.split(TOKEN_GAP).at(-1) ?? '') &&
    !PATH_AFTER.test(after.split(TOKEN_GAP, 1)[0] ?? '')
  );
}

/**
 * A text that reads on, as the server cuts one (`runs`, crates/model/src/knowledge/linking.rs):
 * the texts next to each other that are neither code nor a link, up to anything else.
 */
interface Run {
  /** Where in the text of the block it begins. */
  readonly at: number;
  readonly text: string;
}

/** A block of text, read once for all that is looked for in it. */
interface ReadBlock {
  readonly block: BodyNode;
  /** All of its text, for the words around a name and for what the name is a part of. */
  readonly shown: string;
  readonly runs: readonly Run[];
  /** Where nothing is put in the place of the text. */
  readonly kept: readonly (readonly [number, number])[];
}

function readBlock(block: BodyNode, content: readonly BodyNode[]): ReadBlock {
  const runs: Run[] = [];
  const kept: [number, number][] = [];
  let shown = '';
  let open = '';
  let run = '';
  const endRun = (): void => {
    if (run !== '') runs.push({ at: shown.length - run.length, text: run });
    run = '';
  };
  for (const node of content) {
    const units = unitsOf(node);
    const reads = isText(node) && !isMarked(node, CLOSED_MARKS);
    if (!reads) endRun();
    if (!reads || isMarked(node, ANCHOR_MARKS)) {
      kept.push([shown.length, shown.length + units.length]);
    }
    shown += units;
    open += reads || node.type === 'hardBreak' ? units : OBJECT.repeat(units.length);
    if (reads) run += units;
  }
  endRun();
  // A `[[Title|…]]` over code is no link to the server: it is left whole, as it was written.
  kept.push(...bracketsIn(open).filter(([from, to]) => open.slice(from, to).includes(OBJECT)));
  return { block, shown, runs, kept };
}

/** The mention at `[from, to)` of the run. */
function mentionAt(
  { block, shown, kept }: ReadBlock,
  { at }: Run,
  [from, to]: readonly [number, number],
  waiting: boolean,
): BodyMention {
  const [start, end] = [at + from, at + to];
  const safe =
    !kept.some(([first, last]) => start < last && end > first) &&
    (waiting || isWhole(shown, start, end));
  return { block, from: start, to: end, waiting, safe, context: contextOf(shown, start, end) };
}

/** Where the links by title that wait for the note stand in a run; `wanted` is the name's key. */
const waitingIn = ({ text }: Run, wanted: string): [number, number][] =>
  titleLinksIn(text)
    .filter((link) => titleKey(link.title) === wanted)
    .map((link) => [link.from, link.to]);

/** Where `term` stands in the run, in order: its links by title, and its mentions. */
function placesOf(run: Run, term: string, limit: number): [number, number, boolean][] {
  const places = waitingIn(run, titleKey(term))
    .slice(0, limit)
    .map(([from, to]): [number, number, boolean] => [from, to, true]);
  for (let read = 0, left = limit; left > 0; left -= 1) {
    const found = findMention(run.text.slice(read), term);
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
  if (!body || term === '') return found;
  eachTextBlock(body, (block, content) => {
    if (found.length >= MENTIONS_MAX) return;
    const read = readBlock(block, content);
    for (const run of read.runs) {
      for (const [from, to, waiting] of placesOf(run, term, MENTIONS_MAX - found.length)) {
        found.push(mentionAt(read, run, [from, to], waiting));
      }
    }
  });
  return found;
}

/** What the server makes references of in a text, asked to link one mention in it. */
export interface ServerLinks {
  /** Whether there is any, and each is safe to replace: only then is it asked. */
  readonly safe: boolean;
  /** Those that are not safe; where all are, all of them. `MENTIONS_MAX` at most. */
  readonly mentions: readonly BodyMention[];
}

/**
 * What the server would link (`link_mention`, crates/model/src/knowledge/linking.rs): every
 * link by title that waits for the note, or, where none does, the first mention. The whole
 * body is looked through, for one that is past what a list shows of it is replaced too.
 */
export function serverLinks(body: BodyNode | null, name: string): ServerLinks {
  const term = name.trim();
  const waiting: BodyMention[] = [];
  const unsafe: BodyMention[] = [];
  let first: BodyMention | undefined;
  if (body && term !== '') {
    const wanted = titleKey(term);
    eachTextBlock(body, (block, content) => {
      const read = readBlock(block, content);
      for (const run of read.runs) {
        for (const place of waitingIn(run, wanted)) {
          const mention = mentionAt(read, run, place, true);
          const kind = mention.safe ? waiting : unsafe;
          if (kind.length < MENTIONS_MAX) kind.push(mention);
        }
        const place = first || waiting.length > 0 ? undefined : findMention(run.text, term);
        if (place) first = mentionAt(read, run, place, false);
      }
    });
  }
  if (unsafe.length > 0) return { safe: false, mentions: unsafe };
  if (waiting.length > 0) return { safe: true, mentions: waiting };
  return { safe: first?.safe ?? false, mentions: first ? [first] : [] };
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
 * The body with a reference to the note `id` in the place of one mention of
 * `name` that is safe to replace (`which`: its place among them, the first is
 * 0), or of all of them, and how many that was; the body itself where there
 * is none. Nothing else of it changes.
 */
export function linkMentions<Body extends BodyNode>(
  body: Body,
  name: string,
  id: string,
  which: number | 'all',
): { body: Body; linked: number } {
  const safe = mentionsIn(body, name).filter((mention) => mention.safe);
  const chosen = which === 'all' ? safe : safe.slice(which, which + 1);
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
