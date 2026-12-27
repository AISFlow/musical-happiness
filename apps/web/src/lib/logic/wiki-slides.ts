/**
 * The body of a wiki's page as the slides of a talk, and what the speaker
 * wrote for themselves apart from what the room sees.
 *
 * A slide is some of the page's own blocks, in their order and as they are
 * stored: nothing here makes markup, so a slide is checked and drawn as any
 * body is (editor/BodyView.svelte). The page is parted at its dividers
 * (`rule`), or before each heading of the first two levels (`headings`).
 *
 * The speaker's notes are written on the page itself: a quote or a callout
 * that begins with `Note:` or `노트:`, a comment (`<!-- notes: … -->`), or
 * what stands between `:::notes` and `:::`. The last two are text to the
 * editor, in one paragraph or around several blocks. They are taken out
 * before the page is parted, so that a heading or a divider in a note parts
 * nothing. A marker that nothing closes is text like any other, as an open
 * `:::columns` is; so is one written as code, on a page about writing notes.
 */
import { textOf, type BodyNode } from './body-nodes.ts';

/** What parts the page: its dividers, or its headings of the first two levels. */
export type SplitMode = 'rule' | 'headings';

export interface WikiSlide {
  /** The page's title, shown above the body of the opening slide; empty on every other. */
  readonly cover: string;
  /** What the slide is called: its first heading, else how it begins; empty for one without words. */
  readonly name: string;
  /** How what it shows begins, for a small picture of it. */
  readonly excerpt: string;
  /** What it shows, as a body of its own; none on a slide that is a title alone. */
  readonly body: BodyNode | null;
  /** What the speaker wrote for themselves. */
  readonly notes: BodyNode | null;
}

export interface WikiDeck {
  /** What the page was parted at: `headings` for a page asked by dividers that part nothing. */
  readonly mode: SplitMode;
  /** The page has dividers that part it, so that there is a choice. */
  readonly divided: boolean;
  /** One at least, and `MAX_SLIDES` at most. */
  readonly slides: readonly WikiSlide[];
}

/** The most slides of one talk: the last one holds all that is left of a longer page. */
export const MAX_SLIDES = 200;
const NAME_LENGTH = 80;
const EXCERPT_LENGTH = 160;

/** Stands in a paragraph's line for what is not its text: a formula, a mention, code. */
const OBJECT = '\uFFFC';
const NOTE = '(?:speaker\\s+)?notes?|(?:발표자\\s*)?노트';
const QUOTED = new RegExp(`^\\s*(?:${NOTE})\\s*[:：]`, 'i');
/** A colon after the marker is part of it, but not the first of a `:::` that closes it. */
const OPENS = new RegExp(
  `(?:(?<comment><!--\\s*(?:${NOTE})(?=[\\s:：]|-->))|(?:^|\\n)[^\\S\\n]*:::\\s*(?:${NOTE})(?=[\\s:：]|$))` +
    '(?:\\s*[:：](?!::))?',
  'gi',
);
const CLOSES = { comment: /-->/g, fence: /(?:^|\s):::(?=\s|$)/g };
type Marker = keyof typeof CLOSES;

/** A piece of the page, for the room or for the speaker. */
interface Part {
  readonly node: BodyNode;
  readonly note: boolean;
}

/** Some of the page's blocks, before they are a slide. */
interface Section {
  blocks: BodyNode[];
  notes: BodyNode[];
}

/** The text of a paragraph, a place in it for each thing that is no text a marker is read in. */
function lineOf(paragraph: BodyNode): string {
  return (paragraph.content ?? [])
    .map((inline) => {
      if (inline.type === 'hardBreak') return '\n';
      if (inline.type !== 'text') return OBJECT;
      const text = inline.text ?? '';
      return inline.marks?.some((mark) => mark.type === 'code') ? OBJECT.repeat(text.length) : text;
    })
    .join('');
}

/** The paragraph from one place of its line to another, without the space around; none if empty. */
function cut(paragraph: BodyNode, line: string, from: number, to: number): BodyNode | undefined {
  let [start, end] = [from, to];
  while (start < end && /\s/.test(line.charAt(start))) start += 1;
  while (end > start && /\s/.test(line.charAt(end - 1))) end -= 1;
  const content: BodyNode[] = [];
  let at = 0;
  for (const inline of paragraph.content ?? []) {
    const size = inline.type === 'text' ? (inline.text ?? '').length : 1;
    const [first, last] = [Math.max(start - at, 0), Math.min(end - at, size)];
    at += size;
    if (first >= last) continue;
    content.push(
      inline.type === 'text' ? { ...inline, text: (inline.text ?? '').slice(first, last) } : inline,
    );
  }
  return content.length > 0 ? { ...paragraph, content } : undefined;
}

/** What a quote or a callout that begins with `Note:` says after it; nothing for any other block. */
function quotedNote(block: BodyNode): BodyNode[] | undefined {
  if (block.type !== 'blockquote' && block.type !== 'callout') return undefined;
  const [first, ...rest] = block.content ?? [];
  if (first?.type !== 'paragraph') return undefined;
  const line = lineOf(first);
  const marker = QUOTED.exec(line);
  if (!marker) return undefined;
  const opening = cut(first, line, marker[0].length, line.length);
  return opening ? [opening, ...rest] : rest;
}

/** Where a kind of marker is closed for the last time: the block, and the place in its line. */
function lastClose(lines: readonly string[], marker: Marker): { block: number; at: number } {
  for (let block = lines.length - 1; block >= 0; block -= 1) {
    CLOSES[marker].lastIndex = 0;
    const at = [...(lines[block] ?? '').matchAll(CLOSES[marker])].at(-1)?.index;
    if (at !== undefined) return { block, at };
  }
  return { block: -1, at: -1 };
}

/** The page's blocks, what is a note told apart from what is not. */
function partsOf(blocks: readonly BodyNode[]): Part[] {
  const lines = blocks.map((block) => (block.type === 'paragraph' ? lineOf(block) : ''));
  const last = { comment: lastClose(lines, 'comment'), fence: lastClose(lines, 'fence') };
  const parts: Part[] = [];
  let open: Marker | undefined;
  for (const [index, block] of blocks.entries()) {
    const quoted = open ? undefined : quotedNote(block);
    if (quoted) {
      for (const node of quoted) parts.push({ node, note: true });
      continue;
    }
    const line = lines[index] ?? '';
    /** Where what is not put yet begins, and where the next marker is looked for. */
    let [from, at] = [0, 0];
    const put = (to: number): void => {
      const node = cut(block, line, from, to);
      if (node) parts.push({ node, note: open !== undefined });
    };
    while (block.type === 'paragraph') {
      const pattern: RegExp = open ? CLOSES[open] : OPENS;
      pattern.lastIndex = at;
      const found = pattern.exec(line);
      if (!found) break;
      at = pattern.lastIndex;
      const marker = found.groups?.comment === undefined ? 'fence' : 'comment';
      const { block: closing, at: place } = last[marker];
      // Nothing closes it: it is text.
      if (!open && (closing < index || (closing === index && place < at))) continue;
      put(found.index);
      open = open ? undefined : marker;
      from = at;
    }
    if (from > 0) put(line.length);
    else parts.push({ node: block, note: open !== undefined });
  }
  return parts;
}

const isRule = (node: BodyNode): boolean => node.type === 'horizontalRule';

const partsAt: Record<SplitMode, (node: BodyNode) => boolean> = {
  rule: isRule,
  headings: ({ type, attrs }) => type === 'heading' && (attrs?.level === 1 || attrs?.level === 2),
};

/** Nothing to see at the edge of a slide: a divider, or a paragraph left empty for its room. */
const isBlank = (node: BodyNode): boolean =>
  isRule(node) || (node.type === 'paragraph' && lineOf(node).trim() === '');

function trimmed(blocks: readonly BodyNode[]): BodyNode[] {
  const first = blocks.findIndex((node) => !isBlank(node));
  return first < 0 ? [] : blocks.slice(first, blocks.findLastIndex((node) => !isBlank(node)) + 1);
}

/** The page parted: what is before the first divider or heading, which may be nothing, then the rest. */
function sectionsOf(parts: readonly Part[], mode: SplitMode): Section[] {
  let current: Section = { blocks: [], notes: [] };
  const sections = [current];
  for (const { node, note } of parts) {
    if (!note && partsAt[mode](node)) {
      current = { blocks: [], notes: [] };
      sections.push(current);
    }
    (note ? current.notes : current.blocks).push(node);
  }
  return sections.map(({ blocks, notes }) => ({ blocks: trimmed(blocks), notes }));
}

/** The page's title, unless the page begins with it, or with a title of its own. */
function coverOf(title: string, sections: readonly Section[]): string {
  const first = sections.find(({ blocks }) => blocks.length > 0)?.blocks[0];
  if (first?.type !== 'heading') return title;
  const opens = first === sections[0]?.blocks[0];
  return textOf(first).trim() === title || (opens && first.attrs?.level === 1) ? '' : title;
}

/** What is left past the last slide there may be goes on that one, a line between each two. */
function capped(sections: Section[]): Section[] {
  if (sections.length <= MAX_SLIDES) return sections;
  const rest = sections.slice(MAX_SLIDES - 1);
  const line: BodyNode = { type: 'horizontalRule' };
  return [
    ...sections.slice(0, MAX_SLIDES - 1),
    {
      blocks: rest.flatMap(({ blocks }, index) => (index === 0 ? blocks : [line, ...blocks])),
      notes: rest.flatMap(({ notes }) => notes),
    },
  ];
}

const short = (text: string, length: number): string =>
  text.replace(/\s+/g, ' ').trim().slice(0, length);

function slideOf({ blocks, notes }: Section, cover: string): WikiSlide {
  const heading = blocks.find((node) => node.type === 'heading');
  const words = (nodes: readonly BodyNode[]): string => nodes.map(textOf).join(' ');
  const doc = (nodes: readonly BodyNode[]): BodyNode | null =>
    nodes.length > 0 ? { type: 'doc', content: [...nodes] } : null;
  return {
    cover,
    name: short(cover || (heading ? textOf(heading) : '') || words(blocks), NAME_LENGTH),
    excerpt: short(
      words(blocks.filter((node) => cover !== '' || node !== heading)),
      EXCERPT_LENGTH,
    ),
    body: doc(blocks),
    notes: doc(notes),
  };
}

function slidesOf(title: string, parts: readonly Part[], mode: SplitMode): WikiSlide[] {
  const sections = sectionsOf(parts, mode);
  const cover = coverOf(title, sections);
  const kept: Section[] = [];
  /** Notes of a part that shows nothing go on the slide before it, or wait for the first. */
  let waiting: BodyNode[] = [];
  for (const [index, { blocks, notes }] of sections.entries()) {
    const before = kept.at(-1);
    if (blocks.length > 0 || (index === 0 && cover !== '')) {
      kept.push({ blocks, notes: waiting.concat(notes) });
      waiting = [];
    } else for (const note of notes) (before?.notes ?? waiting).push(note);
  }
  if (kept.length === 0) kept.push({ blocks: [], notes: waiting });
  return capped(kept).map((section, index) => slideOf(section, index === 0 ? cover : ''));
}

/**
 * The slides of a page. Without a `mode`, a page is parted at its dividers
 * when they part it, and at its headings when they do not; a page asked by
 * dividers that has none is parted at its headings too.
 */
export function buildWikiDeck(
  pageTitle: string,
  body: BodyNode | null | undefined,
  { mode }: { mode?: SplitMode | undefined } = {},
): WikiDeck {
  const title = pageTitle.trim();
  const parts = partsOf(body?.content ?? []);
  const ruled = slidesOf(title, parts, 'rule');
  const divided = ruled.length > 1;
  return divided && mode !== 'headings'
    ? { mode: 'rule', divided, slides: ruled }
    : { mode: 'headings', divided, slides: slidesOf(title, parts, 'headings') };
}
