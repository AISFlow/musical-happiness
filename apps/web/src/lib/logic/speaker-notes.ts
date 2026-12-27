/**
 * What the speaker wrote for themselves in a body, apart from what the room
 * sees of it in a talk (wiki-slides.ts).
 *
 * The notes are written in the body itself: a quote or a callout that begins
 * with `Note:` or `노트:`, a comment (`<!-- notes: … -->`), or what stands
 * between `:::notes` and `:::`. The last two are text to the editor, in one
 * line or around several blocks that stand beside each other. They are found
 * at any depth: in an entry of a list, a column, a cell, a toggle, another
 * quote, and in the line of a heading. What is left where one was closes up,
 * and stays a body that may be stored: a block that held nothing else goes
 * with its note, and a cell or a column, whose place the others count on,
 * is left empty.
 *
 * A marker that nothing closes is text like any other, as an open
 * `:::columns` is; so is one written as code, on a page about writing notes.
 */
import type { BodyNode } from './body-nodes.ts';

/** Stands in a line for what is not its text: a formula, a mention, code. */
const OBJECT = '\uFFFC';
const NOTE = '(?:speaker\\s+)?notes?|(?:발표자\\s*)?노트';
const QUOTED = new RegExp(`^\\s*(?:${NOTE})\\s*[:：]`, 'i');
/** A colon after the marker is part of it, but not the first of a `:::` that closes it. */
const OPENS = new RegExp(
  `(?:(?<comment><!--\\s*(?:${NOTE})(?=[\\s:：]|--!?>))|(?:^|\\n)[^\\S\\n]*:::\\s*(?:${NOTE})(?=[\\s:：]|$))` +
    '(?:\\s*[:：](?!::))?',
  'gi',
);
/** A comment ends as one of HTML does, which `--!>` ends too. */
const CLOSES = { comment: /--!?>/g, fence: /(?:^|\s):::(?=\s|$)/g };
type Marker = keyof typeof CLOSES;

/** The blocks that are a line of text, in which a marker is read. */
const LINES = new Set(['paragraph', 'heading', 'detailsSummary']);
/** The blocks that hold blocks, one below the other. */
const BOXES = new Set([
  ...['listItem', 'taskItem', 'blockquote', 'callout'],
  ...['columnItem', 'detailsContent', 'tableCell', 'tableHeader'],
]);
/** The blocks made of parts of one kind, or of a summary and what it opens. */
const FRAMES = new Set([
  ...['bulletList', 'orderedList', 'taskList', 'columnList'],
  ...['table', 'tableRow', 'details'],
]);
const ENTRIES = new Set(['listItem', 'taskItem']);
const BLANK: BodyNode = { type: 'paragraph' };

/** A piece of a body, for the room or for the speaker. */
export interface Part {
  readonly node: BodyNode;
  readonly note: boolean;
  /** Which block of the body it is, or is of. */
  readonly at: number;
}

/** From one place of a line to another. */
type Stretch = readonly [from: number, to: number];

const textIn = (inline: BodyNode): string => {
  if (inline.type === 'text') return inline.text ?? '';
  return inline.type === 'hardBreak' ? '\n' : OBJECT;
};

/** The text of a line, a place in it for each thing that is no text a marker is read in. */
export function lineOf(block: BodyNode): string {
  return (block.content ?? [])
    .map((inline) => {
      const text = textIn(inline);
      return inline.marks?.some((mark) => mark.type === 'code') ? OBJECT.repeat(text.length) : text;
    })
    .join('');
}

const isSpace = (line: string, at: number): boolean => /\s/.test(line.charAt(at));

/** A stretch without the space around it. */
function bare(line: string, [from, to]: Stretch): Stretch {
  let [start, end] = [from, to];
  while (start < end && isSpace(line, start)) start += 1;
  while (end > start && isSpace(line, end - 1)) end -= 1;
  return [start, end];
}

/** What stands in each of some stretches, the one after the other: the line is gone over once. */
function piecesOf(block: BodyNode, stretches: readonly Stretch[]): BodyNode[][] {
  const pieces: BodyNode[][] = stretches.map(() => []);
  let [start, next] = [0, 0];
  for (const inline of block.content ?? []) {
    const text = textIn(inline);
    const end = start + text.length;
    for (let stretch = stretches[next]; stretch && stretch[0] < end; stretch = stretches[next]) {
      const [from, to] = stretch;
      const within = text.slice(Math.max(from - start, 0), to - start);
      if (within !== '') {
        pieces[next]?.push(inline.type === 'text' ? { ...inline, text: within } : inline);
      }
      if (to > end) break;
      next += 1;
    }
    start = end;
  }
  return pieces;
}

/** What the room is left of a line: closed up where a note was, as if it had not been there. */
function leftOf(block: BodyNode, line: string, stretches: readonly Stretch[]): BodyNode[] {
  const left: Stretch[] = [];
  /** What is before ends in space, or is the beginning: the space after it would be one too many. */
  let spaced = true;
  for (const [from, to] of stretches) {
    let start = from;
    while (spaced && start < to && isSpace(line, start)) start += 1;
    if (start === to) continue;
    left.push([start, to]);
    spaced = isSpace(line, to - 1);
  }
  const last = left.pop();
  if (last) left.push(bare(line, last));
  const content: BodyNode[] = [];
  for (const node of piecesOf(block, left).flat()) {
    const before = content.at(-1);
    // One text again, where only a note stood in it.
    if (before?.type === 'text' && node.type === 'text' && before.marks === node.marks) {
      content[content.length - 1] = { ...node, text: `${before.text ?? ''}${node.text ?? ''}` };
    } else content.push(node);
  }
  return content;
}

/** Each note of a line as a paragraph; none of one that says nothing. */
const notesOf = (block: BodyNode, line: string, stretches: readonly Stretch[]): BodyNode[] =>
  piecesOf(
    block,
    stretches.map((stretch) => bare(line, stretch)),
  )
    .filter((content) => content.length > 0)
    .map((content) => ({ type: 'paragraph', content }));

/** What a quote or a callout that begins with `Note:` says after it; nothing for any other block. */
function quotedNote(block: BodyNode): BodyNode[] | undefined {
  if (block.type !== 'blockquote' && block.type !== 'callout') return undefined;
  const [first, ...rest] = block.content ?? [];
  if (!first || !LINES.has(first.type)) return undefined;
  const line = lineOf(first);
  const marker = QUOTED.exec(line);
  return marker ? [...notesOf(first, line, [[marker[0].length, line.length]]), ...rest] : undefined;
}

/** Where a kind of marker is closed for the last time: the block, and the place in its line. */
function lastClose(lines: readonly (string | undefined)[], marker: Marker): Stretch {
  for (let block = lines.length - 1; block >= 0; block -= 1) {
    // `matchAll` begins where the last reading with the pattern ended.
    CLOSES[marker].lastIndex = 0;
    const at = [...(lines[block] ?? '').matchAll(CLOSES[marker])].at(-1)?.index;
    if (at !== undefined) return [block, at];
  }
  return [-1, -1];
}

interface ReadLine {
  readonly room: Stretch[];
  readonly notes: Stretch[];
  /** What is open after the line: a note that goes on in the next block. */
  readonly open: Marker | undefined;
}

/** Reads the markers of a line; `closed` says whether one opened there is closed after a place of it. */
function readLine(
  line: string,
  before: Marker | undefined,
  closed: (marker: Marker, after: number) => boolean,
): ReadLine {
  const room: Stretch[] = [];
  const notes: Stretch[] = [];
  let open = before;
  /** Where what is not put yet begins, and where the next marker is looked for. */
  let [from, at] = [0, 0];
  for (;;) {
    const pattern: RegExp = open ? CLOSES[open] : OPENS;
    pattern.lastIndex = at;
    const found = pattern.exec(line);
    if (!found) break;
    at = pattern.lastIndex;
    const marker = found.groups?.comment === undefined ? 'fence' : 'comment';
    // Nothing closes it: it is text.
    if (!open && !closed(marker, at)) continue;
    (open ? notes : room).push([from, found.index]);
    open = open ? undefined : marker;
    from = at;
  }
  (open ? notes : room).push([from, line.length]);
  return { room, notes, open };
}

/** The blocks of a body, or of a block that holds some, what is a note told apart from what is not. */
export function partsOf(blocks: readonly BodyNode[]): Part[] {
  const lines = blocks.map((block) => (LINES.has(block.type) ? lineOf(block) : undefined));
  const last = { comment: lastClose(lines, 'comment'), fence: lastClose(lines, 'fence') };
  const parts: Part[] = [];
  let open: Marker | undefined;
  for (const [at, block] of blocks.entries()) {
    const put = (nodes: readonly BodyNode[], note: boolean): void => {
      for (const node of nodes) parts.push({ node, note, at });
    };
    const line = lines[at];
    const quoted = open ? undefined : quotedNote(block);
    if (quoted) put(quoted, true);
    else if (line === undefined && open) put([block], true);
    else if (line === undefined) {
      const { left, notes } = apart(block);
      put(left ? [left] : [], false);
      put(notes, true);
    } else {
      const read = readLine(line, open, (marker, after) => {
        const [closing, place] = last[marker];
        return closing > at || (closing === at && place >= after);
      });
      // No marker in it: the block as it is.
      if (read.room.length + read.notes.length === 1) put([block], open !== undefined);
      else {
        const content = leftOf(block, line, read.room);
        put(content.length > 0 ? [{ ...block, content }] : [], false);
        put(notesOf(block, line, read.notes), true);
      }
      open = read.open;
    }
  }
  return parts;
}

/** What stays where a part of a frame held nothing but notes: its place, unless it is an entry of a list. */
function emptied(part: BodyNode): BodyNode[] {
  if (ENTRIES.has(part.type)) return [];
  if (part.type === 'detailsSummary') return [{ type: part.type }];
  const content = part.type === 'tableRow' ? (part.content ?? []).flatMap(emptied) : [BLANK];
  return [{ ...part, content }];
}

/** A block without the notes in it, and those; nothing is left of one that held only notes. */
function apart(block: BodyNode): { left?: BodyNode; notes: BodyNode[] } {
  const held = block.content ?? [];
  const notes: BodyNode[] = [];
  let left: BodyNode[] = [];
  if (BOXES.has(block.type)) {
    for (const { node, note } of partsOf(held)) (note ? notes : left).push(node);
    // An entry of a list begins with a paragraph.
    if (ENTRIES.has(block.type) && left[0] && left[0].type !== 'paragraph') left.unshift(BLANK);
  } else if (FRAMES.has(block.type)) {
    const parts = held.map((part) => partsOf([part]));
    for (const { node } of parts.flat().filter(({ note }) => note)) notes.push(node);
    const stays = parts.map((each) => each.filter(({ note }) => !note).map(({ node }) => node));
    if (stays.some((each) => each.length > 0)) {
      left = held.flatMap((part, at) => (stays[at]?.length ? stays[at] : emptied(part)));
    }
  } else return { left: block, notes };
  // Untouched, it is the block that is stored, not a copy.
  if (left.length === held.length && left.every((node, at) => node === held[at])) {
    return { left: block, notes };
  }
  return left.length > 0 ? { left: { ...block, content: left }, notes } : { notes };
}

/** What the room sees of a body: none where it was notes alone. */
export function withoutNotes(body: BodyNode | null): BodyNode | null {
  const content = partsOf(body?.content ?? [])
    .filter(({ note }) => !note)
    .map(({ node }) => node);
  return content.length > 0 ? { type: 'doc', content } : null;
}
