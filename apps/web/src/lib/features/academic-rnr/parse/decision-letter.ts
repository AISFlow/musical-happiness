/**
 * A decision letter read into items, deterministically: the same text gives
 * the same items. A referee's heading (lines.ts) starts that referee's
 * part, and a section's heading ("Major comments") a block of it of that
 * severity. In a block, a numbered comment starts an item and what follows
 * it goes on with it; bullets start items in a block that numbers nothing.
 * A referee who numbers nothing has an item of each paragraph. What comes
 * before the first heading (the editor's greeting), what comes before a
 * block's first comment (a summary of the paper), and a referee's unnamed
 * paragraphs where they number their comments elsewhere are passed over,
 * and counted.
 *
 * An item's severity is its section's; outside one, what its words say of
 * it (a typo is editorial), and major otherwise. Its code is given in the
 * letter's order (model.ts `numbered`).
 */
import type { RnrSeverity, RnrSource } from '$lib/logic/rnr-schema.ts';

import { itemKey, numbered, titleOf, type RnrItem } from '../model.ts';

import { cleanLetter, readLine, type Line } from './lines.ts';

/** The longest letter read, in characters; the rest is not read. */
export const MAX_LETTER_CHARS = 1_000_000;
/** The most items a letter gives. */
export const MAX_ITEMS = 500;

export interface ReadLetter {
  items: RnrItem[];
  /** Paragraphs passed over: greetings, summaries, a referee's unnumbered intro. */
  passedOver: number;
  /** The letter was longer than `MAX_LETTER_CHARS`, or gave more than `MAX_ITEMS` items. */
  cut: boolean;
}

interface Block {
  source: RnrSource | undefined;
  severity: RnrSeverity | undefined;
  lines: Line[];
}

/** The letter's lines in blocks: one per referee's heading and per section's heading under it. */
function blocksOf(lines: readonly Line[]): Block[] {
  const blocks: Block[] = [{ source: undefined, severity: undefined, lines: [] }];
  const add = (source: RnrSource | undefined, severity: RnrSeverity | undefined, rest: string) => {
    const block: Block = { source, severity, lines: [] };
    if (rest) block.lines.push({ kind: 'text', text: rest });
    blocks.push(block);
  };
  for (const line of lines) {
    const current = blocks.at(-1);
    if (!current) continue;
    if (line.kind === 'source') add(line.source, undefined, line.rest);
    else if (line.kind === 'section') add(current.source, line.severity, line.rest);
    else if (line.kind !== 'label') current.lines.push(line);
  }
  return blocks.filter((block) => block.lines.some((line) => line.kind !== 'blank'));
}

/** What starts an item in a block: numbers where it has any, else bullets, else nothing. */
function startsOf(block: Block): 'numbered' | 'bullet' | undefined {
  if (block.lines.some((line) => line.kind === 'numbered')) return 'numbered';
  if (block.lines.some((line) => line.kind === 'bullet')) return 'bullet';
  return undefined;
}

/** A piece of an item: a line of text, a bullet inside it, or a paragraph's end. */
const textOf = (line: Line): string | undefined =>
  line.kind === 'text'
    ? line.text
    : line.kind === 'numbered' || line.kind === 'bullet'
      ? `- ${line.rest}`
      : undefined;

/** Lines joined as a comment: a line's wrap a space, a blank line a paragraph's end. */
function joined(pieces: readonly (string | undefined)[]): string {
  const paragraphs: string[][] = [[]];
  for (const piece of pieces) {
    const last = paragraphs.at(-1) ?? [];
    if (piece === undefined) {
      if (last.length > 0) paragraphs.push([]);
    } else if (piece.startsWith('- ') && last.length > 0) {
      paragraphs.push([piece]);
    } else {
      last.push(piece);
    }
  }
  return paragraphs
    .map((lines) => lines.join(' ').replace(/\s+/g, ' ').trim())
    .filter((text) => text !== '')
    .join('\n\n');
}

/** The comments of a block that numbers (or bullets) them; how many paragraphs before the first. */
function markedComments(block: Block, start: 'numbered' | 'bullet'): [string[], number] {
  const comments: (string | undefined)[][] = [];
  let intro = 0;
  let inIntro = false;
  for (const line of block.lines) {
    if (line.kind === start) {
      comments.push([line.rest]);
      continue;
    }
    const current = comments.at(-1);
    if (current) current.push(line.kind === 'blank' ? undefined : textOf(line));
    else if (line.kind === 'blank') inIntro = false;
    else if (!inIntro) [intro, inIntro] = [intro + 1, true];
  }
  return [
    comments.map((pieces) => withoutSignOff(joined(pieces))).filter((text) => text !== ''),
    intro,
  ];
}

const SIGN_OFF =
  /^(?:sincerely|best(?:\s+(?:regards|wishes))?|kind(?:est)?\s+regards|regards|yours(?:\s+(?:sincerely|truly))?|thank\s+you|감사합니다|이상입니다)\b/iu;
const isSignOff = (paragraph: string): boolean =>
  paragraph.length <= 80 && SIGN_OFF.test(paragraph);

/** A comment without the sign-off that may close the letter after it, and what follows that. */
function withoutSignOff(comment: string): string {
  const paragraphs = comment.split('\n\n');
  const end = paragraphs.findIndex((paragraph, at) => at > 0 && isSignOff(paragraph));
  return (end < 0 ? paragraphs : paragraphs.slice(0, end)).join('\n\n');
}

/** A paragraph of each item, where the block numbers nothing; sign-offs aside. */
function paragraphComments(block: Block): [string[], number] {
  const text = joined(
    block.lines.map((line) => (line.kind === 'blank' ? undefined : textOf(line))),
  );
  const paragraphs = text === '' ? [] : text.split('\n\n');
  const comments = paragraphs.filter((one) => !isSignOff(one));
  return [comments, paragraphs.length - comments.length];
}

const EDITORIAL_WORDS =
  /\b(?:typos?|typographical|grammar|grammatical|spelling|proofread(?:ing)?|punctuation|wording|copy-?edit(?:ing)?)\b|오탈자|오타|맞춤법|띄어쓰기|문법|표기/iu;
const MINOR_WORDS = /\bminor\b|사소|경미/iu;

/** The severity of a comment outside a section: what its words say, major otherwise. */
export function severityOf(comment: string): RnrSeverity {
  if (EDITORIAL_WORDS.test(comment)) return 'editorial';
  if (MINOR_WORDS.test(comment)) return 'minor';
  return 'major';
}

/** A comment's severity in a section of `section`: the section's, but a typo among minor ones is editorial. */
export function severityIn(section: RnrSeverity | undefined, comment: string): RnrSeverity {
  if (section === undefined) return severityOf(comment);
  return section === 'minor' && EDITORIAL_WORDS.test(comment) ? 'editorial' : section;
}

/** The comments of one referee's blocks, and how many paragraphs were passed over. */
function commentsOf(blocks: readonly Block[]): [RnrItem[], number] {
  const marks = blocks.some((block) => startsOf(block) !== undefined);
  const items: RnrItem[] = [];
  let passedOver = 0;
  for (const block of blocks) {
    const source = block.source;
    const start = startsOf(block);
    const intro = marks && block.severity === undefined && start === undefined;
    const paragraphs = joined(
      block.lines.map((line) => (line.kind === 'blank' ? undefined : textOf(line))),
    );
    if (source === undefined || intro) {
      passedOver += paragraphs === '' ? 0 : paragraphs.split('\n\n').length;
      continue;
    }
    const [comments, skipped] = start ? markedComments(block, start) : paragraphComments(block);
    passedOver += skipped;
    for (const comment of comments) {
      items.push({
        key: itemKey(),
        source,
        severity: severityIn(block.severity, comment),
        title: titleOf(comment),
        comment,
        code: '',
      });
    }
  }
  return [items, passedOver];
}

/** The items of a decision letter (`text`), numbered in the letter's order. */
export function readDecisionLetter(text: string): ReadLetter {
  const long = text.length > MAX_LETTER_CHARS;
  const lines = cleanLetter(long ? text.slice(0, MAX_LETTER_CHARS) : text)
    .split('\n')
    .map(readLine);
  const blocks = blocksOf(lines);
  const sources = [...new Set(blocks.map((block) => block.source))];
  const items: RnrItem[] = [];
  let passedOver = 0;
  for (const source of sources) {
    const [found, skipped] = commentsOf(blocks.filter((block) => block.source === source));
    items.push(...found);
    passedOver += skipped;
  }
  return {
    items: numbered(items.slice(0, MAX_ITEMS)),
    passedOver,
    cut: long || items.length > MAX_ITEMS,
  };
}
