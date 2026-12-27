/**
 * The body of a wiki's page as the slides of a talk.
 *
 * A slide is some of the page's own blocks, in their order and as they are
 * stored: nothing here makes markup, so a slide is checked and drawn as any
 * body is (editor/BodyView.svelte). The page is parted at its dividers
 * (`rule`), or before each heading of the first two levels (`headings`).
 * What the speaker wrote for themselves (speaker-notes.ts) is taken out
 * first, so that a heading or a divider in a note parts nothing.
 */
import { textOf, type BodyNode } from './body-nodes.ts';
import { lineOf, partsOf, type Part } from './speaker-notes.ts';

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
  /** Which block of the page it begins with, however the page is parted; -1 for a title alone. */
  readonly from: number;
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

/** Some of the page's blocks, before they are a slide. */
interface Section {
  blocks: BodyNode[];
  notes: BodyNode[];
  /** The place on the page of the first block. */
  from: number;
}

const isRule = (node: BodyNode): boolean => node.type === 'horizontalRule';

const partsAt: Record<SplitMode, (node: BodyNode) => boolean> = {
  rule: isRule,
  headings: ({ type, attrs }) => type === 'heading' && (attrs?.level === 1 || attrs?.level === 2),
};

/** Nothing to see at the edge of a slide: a divider, or a paragraph left empty for its room. */
const isBlank = (node: BodyNode): boolean =>
  isRule(node) || (node.type === 'paragraph' && lineOf(node).trim() === '');

/** The page parted: what is before the first divider or heading, which may be nothing, then the rest. */
function sectionsOf(parts: readonly Part[], mode: SplitMode): Section[] {
  let current: { blocks: Part[]; notes: BodyNode[] } = { blocks: [], notes: [] };
  const sections = [current];
  for (const part of parts) {
    if (part.note) {
      current.notes.push(part.node);
      continue;
    }
    if (partsAt[mode](part.node)) {
      current = { blocks: [], notes: [] };
      sections.push(current);
    }
    current.blocks.push(part);
  }
  return sections.map(({ blocks, notes }) => {
    const first = blocks.findIndex(({ node }) => !isBlank(node));
    const seen =
      first < 0 ? [] : blocks.slice(first, blocks.findLastIndex(({ node }) => !isBlank(node)) + 1);
    return { blocks: seen.map(({ node }) => node), notes, from: seen[0]?.at ?? -1 };
  });
}

/** The page's title, unless the page begins with it, or with a title of its own. */
function coverOf(title: string, sections: readonly Section[]): string {
  const first = sections.find(({ blocks }) => blocks.length > 0)?.blocks[0];
  if (first?.type !== 'heading') return title;
  const opens = first === sections[0]?.blocks[0];
  return textOf(first).trim() === title || (opens && first.attrs?.level === 1) ? '' : title;
}

const sizeOf = (node: BodyNode): number =>
  (node.content ?? []).reduce((sum, child) => sum + sizeOf(child), 1);

/**
 * What is left past the last slide there may be goes on that one, a line
 * between each two, unless the lines make it a larger body than is drawn.
 */
function capped(sections: Section[], maxNodes: number): Section[] {
  const rest = sections.slice(MAX_SLIDES - 1);
  if (rest.length <= 1) return sections;
  const line: BodyNode = { type: 'horizontalRule' };
  const blocks = rest.flatMap((section) => section.blocks);
  const size = blocks.reduce((sum, node) => sum + sizeOf(node), 1);
  const lined = size + rest.length - 1 <= maxNodes;
  return [
    ...sections.slice(0, MAX_SLIDES - 1),
    {
      blocks: lined
        ? rest.flatMap((section, index) =>
            index === 0 ? section.blocks : [line, ...section.blocks],
          )
        : blocks,
      notes: rest.flatMap(({ notes }) => notes),
      from: rest[0]?.from ?? -1,
    },
  ];
}

const short = (text: string, length: number): string =>
  text.replace(/\s+/g, ' ').trim().slice(0, length);

function slideOf({ blocks, notes, from }: Section, cover: string): WikiSlide {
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
    from,
  };
}

function slidesOf(
  title: string,
  parts: readonly Part[],
  mode: SplitMode,
  maxNodes: number,
): WikiSlide[] {
  const sections = sectionsOf(parts, mode);
  const cover = coverOf(title, sections);
  const kept: Section[] = [];
  /** Notes of a part that shows nothing go on the slide before it, or wait for the first. */
  let waiting: BodyNode[] = [];
  for (const [index, { blocks, notes, from }] of sections.entries()) {
    const before = kept.at(-1);
    if (blocks.length > 0 || (index === 0 && cover !== '')) {
      kept.push({ blocks, notes: waiting.concat(notes), from });
      waiting = [];
    } else for (const note of notes) (before?.notes ?? waiting).push(note);
  }
  if (kept.length === 0) kept.push({ blocks: [], notes: waiting, from: -1 });
  return capped(kept, maxNodes).map((section, index) => slideOf(section, index === 0 ? cover : ''));
}

/**
 * The slides of a page. Without a `mode`, a page is parted at its dividers
 * when they part it, and at its headings when they do not; a page asked by
 * dividers that has none is parted at its headings too. No slide is made a
 * larger body than one of `maxNodes`, the most the page itself may be.
 */
export function buildWikiDeck(
  pageTitle: string,
  body: BodyNode | null | undefined,
  {
    mode,
    maxNodes = Infinity,
  }: { mode?: SplitMode | undefined; maxNodes?: number | undefined } = {},
): WikiDeck {
  const title = pageTitle.trim();
  const parts = partsOf(body?.content ?? []);
  const ruled = slidesOf(title, parts, 'rule', maxNodes);
  const divided = ruled.length > 1;
  return divided && mode !== 'headings'
    ? { mode: 'rule', divided, slides: ruled }
    : { mode: 'headings', divided, slides: slidesOf(title, parts, 'headings', maxNodes) };
}
